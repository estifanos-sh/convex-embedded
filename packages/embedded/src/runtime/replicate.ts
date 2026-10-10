import { remoteClosed } from "../lib/error";
import { Backoff } from "../lib/backoff";
import { getTimerTime } from "../lib/time";
import { consumeRemoteTick, remoteDiagnostics, remotePendingIsEmpty, remotePullError } from "./rev";
import {
  connectionError,
  type ConnectionFrame,
  type EmbeddedReplicationConnectionState,
} from "./connection";
import type { Runner } from "./runner";
import type { Attributes, Live, Trace } from "./trace";
import type { RemoteSurface, RemoteTick } from "../storage/types";

export const REMOTE_REPLICATE_ERROR_DELAY_MS = 5_000;
const REPLICATE_BACKOFF = new Backoff(REMOTE_REPLICATE_ERROR_DELAY_MS, 60_000);

interface ReplicationOptions {
  paused?: () => boolean;
  fresh?: () => boolean;
  terminal?: (error: unknown) => boolean;
  /** Called once the loop has stopped on a terminal error, after that error was reported. */
  ended?: (error: unknown) => void;
  /** A turn starts, and ends: `failed` when it threw and the loop now waits out a backoff. */
  lifecycle?: { active: () => void; settled: (failed: boolean) => void };
}

/**
 * The pull loop against one remote surface. A local commit or a remote wake schedules a pull; a
 * pull that fails backs off exponentially until one succeeds, and a pull diagnostic backs off
 * only on the tick that reports it. A refused query is reported on its own watch, never here.
 */
export class Replication {
  /** `idle` waits for a wake or a timer; `pull` has one in flight; `stopped` is terminal. */
  state: "idle" | "pull" | "stopped" = "idle";
  private woken = false;
  private wakes = 0;
  private progress = true;
  /** Uploads the last turn left queued; a turn that drained some runs again for the rest. */
  private uploads = Number.POSITIVE_INFINITY;
  private notBefore = 0;
  private immediate = false;
  private timer: (ReturnType<typeof setTimeout> & { unref?(): void }) | undefined;
  private queued = false;
  private turn: Promise<void> | undefined;
  private attempt = 0;
  private errors = 0;
  private diagnostic: EmbeddedReplicationConnectionState | undefined;
  private reported: EmbeddedReplicationConnectionState = { status: "starting" };
  private readonly scopeWrite: RemoteSurface["scope"]["write"];
  private readonly hookedWrite: RemoteSurface["scope"]["write"];
  private readonly stops: Array<(() => void) | undefined>;

  constructor(
    private readonly remote: RemoteSurface,
    private readonly runner: Runner,
    private readonly identity: () => Promise<void>,
    private readonly connection: (frame: ConnectionFrame, tick?: RemoteTick) => void,
    private readonly options: ReplicationOptions = {},
  ) {
    const scope = remote.scope;
    this.scopeWrite = scope.write.bind(scope);
    this.hookedWrite = async (next) => {
      await this.scopeWrite(next);
      this.wake();
    };
    scope.write = this.hookedWrite;
    this.stops = [
      runner.changes.subscribe((commit) => {
        if (commit.source === "local") this.wake(false, true);
      }),
      runner.remote?.wake?.subscribe(() => this.wake()),
    ];
    this.frame({ status: "starting" });
    queueMicrotask(() => this.run());
  }

  wake(immediate = false, progress = false): void {
    if (immediate) {
      this.notBefore = 0;
      this.errors = 0;
      this.immediate = true;
    }
    this.wakes++;
    if (progress) this.progress = true;
    if (this.state === "stopped" || this.paused()) return;
    if (this.state === "pull") {
      this.woken = true;
      return;
    }
    this.schedule(Math.max(0, this.notBefore - getTimerTime()));
  }

  /** Consumes a tick the remote surface delivered outside the pull loop. */
  tick(tick: RemoteTick): void {
    if (this.state === "stopped") return;
    describe(this.runner.trace, tick, () => this.settle(tick));
    // A transport that just reconnected has proven the deployment reachable, so a backoff earned
    // while it was unreachable no longer applies.
    if (tick.reconnected) this.wake(true);
  }

  /** Stops the loop; resolves once the turn in flight, if any, has settled. */
  stop(): Promise<void> {
    this.state = "stopped";
    if (this.timer !== undefined) clearTimeout(this.timer);
    if (this.remote.scope.write === this.hookedWrite) this.remote.scope.write = this.scopeWrite;
    for (const stop of this.stops) stop?.();
    this.frame({ status: "closed" });
    return this.turn ?? Promise.resolve();
  }

  private readonly paused = () => this.options.paused?.() === true;
  private readonly stale = () => this.options.fresh?.() === false;

  private frame(next: EmbeddedReplicationConnectionState, tick?: RemoteTick): void {
    this.reported = next;
    this.runner.remote?.connected?.(next.status === "online");
    this.connection({ replication: next }, tick);
  }

  private online(tick: RemoteTick): EmbeddedReplicationConnectionState {
    if (remotePendingIsEmpty(tick.pending)) return { status: "online", sync: "idle" };
    if (tick.pending !== undefined) return { status: "online", sync: "queued" };
    return this.reported.status === "online" ? this.reported : { status: "online", sync: "queued" };
  }

  private failed(error: unknown): EmbeddedReplicationConnectionState {
    return remoteClosed(error) && this.diagnostic
      ? this.diagnostic
      : { status: "error", error: connectionError(error, "EMBEDDED_REPLICATION") };
  }

  // A pull diagnostic holds the connection in error until a tick reports none. A query the
  // deployment or the replica refused is not one: it reaches that query's watchers alone.
  private settle(tick: RemoteTick): void {
    const held = remotePullError(tick);
    // A diagnostic a later turn of the same delivery already cleared is still reported once.
    const cleared = held === undefined ? remoteDiagnostics(tick).at(-1) : undefined;
    if (cleared !== undefined) {
      this.frame(
        { status: "error", error: connectionError(cleared, "EMBEDDED_REPLICATION") },
        tick,
      );
    }
    this.diagnostic =
      held === undefined
        ? undefined
        : { status: "error", error: connectionError(held, "EMBEDDED_REPLICATION") };
    consumeRemoteTick(tick, this.runner);
    if (this.diagnostic) this.frame(this.diagnostic, tick);
    else if (tick.connected === false) this.frame({ status: "offline" }, tick);
    else if (
      tick.connected === true ||
      remotePendingIsEmpty(tick.pending) ||
      this.reported.status !== "offline"
    ) {
      this.frame(this.online(tick), tick);
    } else {
      this.connection({}, tick);
    }
  }

  private schedule(delay: number): void {
    if (this.state === "stopped" || this.paused()) return;
    if (this.timer !== undefined) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
    if (delay <= 0) {
      if (this.queued) return;
      this.queued = true;
      queueMicrotask(() => {
        this.queued = false;
        this.run();
      });
      return;
    }
    this.timer = setTimeout(() => this.run(), delay);
    this.timer.unref?.();
  }

  private backoff(): number {
    return REPLICATE_BACKOFF.wait(this.errors - 1);
  }

  private run(): void {
    if (this.state !== "idle" || this.paused()) return;
    if (this.timer !== undefined) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
    this.state = "pull";
    this.woken = false;
    const progress = this.progress;
    this.progress = false;
    this.attempt += 1;
    this.options.lifecycle?.active();
    let nextDelay: number | undefined;
    let failed = false;
    const requestedWakes = this.wakes;
    this.wakes = 0;
    const live = this.runner.trace.open("remote.tick", {
      attempt: this.attempt,
      wake_count: requestedWakes,
    });
    this.turn = this.identity()
      .then(() => this.remote.pull(progress))
      .then((tick) => {
        if (this.stale()) return;
        this.immediate = false;
        if (this.runner.trace.observed) {
          live.set(tickAttributes(tick));
          tickEvents(tick, live);
        }
        if (this.state !== "stopped") this.settle(tick);
        const delay = this.woken ? 0 : undefined;
        // A diagnostic is reported on the tick it happens and then held by the driver, which pulls
        // everything else as before. Only the reporting tick backs off; a loop that kept backing
        // off for a held diagnostic would starve every other subscription of its results.
        if (tick.pullDiagnostics > 0 && this.diagnostic) {
          if (progress) this.progress = true;
          this.errors += 1;
          const retryDelay = this.backoff();
          this.notBefore = getTimerTime() + retryDelay;
          live.set({ next_run_at: this.notBefore });
          nextDelay = retryDelay;
          return;
        }
        this.notBefore = 0;
        this.errors = 0;
        if (tick.connected === false && progress) this.progress = true;
        // A turn drains a bounded number of uploads, and a replay naming a file waits for its
        // upload: while a turn shrinks the queue, the next one takes up the rest.
        const uploads = tick.pending?.uploads ?? 0;
        const drained = uploads > 0 && uploads < this.uploads;
        this.uploads = uploads > 0 ? uploads : Number.POSITIVE_INFINITY;
        if (uploads > 0) this.progress = true;
        const next = drained ? 0 : delay;
        if (tick.connected === undefined && next !== undefined) {
          live.set({ next_run_at: getTimerTime() + next });
        }
        nextDelay = next;
      })
      .catch((error: unknown) => {
        if (this.stale()) return;
        failed = true;
        if (progress) this.progress = true;
        if (this.options.terminal?.(error) === true) {
          this.state = "stopped";
          this.frame(this.failed(error));
          this.runner.trace.close(live, error);
          this.options.ended?.(error);
          return;
        }
        if (this.paused()) {
          this.immediate = false;
          this.notBefore = 0;
          this.errors = 0;
          this.frame({ status: "offline" });
          this.runner.trace.close(live, error);
          return;
        }
        const retryImmediately = this.immediate;
        this.immediate = false;
        this.errors += 1;
        const delay = retryImmediately ? 0 : this.backoff();
        this.notBefore = getTimerTime() + delay;
        live.set({ next_run_at: this.notBefore });
        this.frame(this.failed(error));
        this.runner.trace.close(live, error);
        nextDelay = delay;
      })
      .finally(() => {
        this.runner.trace.close(live);
        if (this.state === "pull") this.state = "idle";
        this.options.lifecycle?.settled(failed);
        if (this.paused()) return;
        if (this.woken) {
          this.schedule(Math.max(0, this.notBefore - getTimerTime()));
        } else if (nextDelay !== undefined) {
          this.schedule(nextDelay);
        }
      });
  }
}

/** One closed `remote.tick` span for a tick the surface delivered outside a pull. */
export function describe(trace: Trace, tick: RemoteTick, run?: (live: Live) => void): void {
  const observed = trace.observed;
  const live = trace.open("remote.tick", observed ? tickAttributes(tick) : {});
  if (observed) tickEvents(tick, live);
  run?.(live);
  trace.close(live);
}

function tickAttributes(tick: RemoteTick): Attributes {
  const events = tick.events;
  return {
    // The pull outcome's own error, kept as an attribute: the span itself completed.
    error: remotePullError(tick),
    "pull.attempted": tick.pullAttempted,
    "pull.changes": tick.pullChangesApplied,
    "pull.snapshots": tick.pullSnapshots,
    "pull.diagnostics": tick.pullDiagnostics,
    "push.attempted": tick.pushAttempted,
    "push.accepted": tick.pushAccepted,
    "push.rebases": tick.pushRebases,
    "push.failed": tick.pushFailed,
    "push.error": events.find((event) => event.kind === "pushError")?.cause,
    rows_applied: tick.rowsApplied,
    changed_tables: [
      ...new Set(events.flatMap((event) => (event.kind === "row" ? [event.row.table] : []))),
    ],
    received: tick.received,
    sent: tick.sent,
    pushed: tick.pushed,
    retained_revisions: events.filter((event) => event.kind === "revision").length,
    "store.jobs": tick.storeJobs,
    "store.wait_ms": tick.storeWaitMs,
    turn_ms: tick.turnMs,
    receive_ms: tick.receiveMs,
    settle_ms: tick.settleMs,
    dispatch_ms: tick.dispatchMs,
    plan_ms: tick.planMs,
    page_write_ms: tick.pageWriteMs,
    "hosted.wait_ms": tick.hostedWaitMs,
    "hosted.push_ms_max": tick.pushHostedMsMax,
    "queued.inflight": tick.pending?.inflight,
    "queued.mutations": tick.pending?.mutations,
    "queued.settlements": tick.pending?.settlements,
    "queued.uploads": tick.pending?.uploads,
    "queued.scope": tick.pending?.scope,
    connected: tick.connected,
    reconnected: tick.reconnected,
  };
}

function tickEvents(tick: RemoteTick, live: Live): void {
  for (const event of tick.events) {
    switch (event.kind) {
      case "refusal":
        live.event("refused", {
          result: event.refusal.resultCacheKey,
          cause: event.refusal.message,
        });
        break;
      case "revision":
        live.event("retained", {
          table: event.reroot.table,
          id: event.reroot.id,
          rev: event.reroot.revId,
        });
        break;
      case "settlement": {
        const settlement = event.settlement;
        live.event("settled", {
          mutation: settlement.mutationId,
          function: settlement.functionName,
          outcome: settlement.outcome,
          hosted_ms: settlement.hostedMs,
          ...(settlement.outcome === "applied"
            ? {}
            : { code: settlement.code, cause: settlement.cause?.message }),
          ...("refusal" in settlement ? { refusal: settlement.refusal } : {}),
        });
        break;
      }
      default:
        break;
    }
  }
}
