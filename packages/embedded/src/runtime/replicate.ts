import { remoteClosed } from "../lib/error";
import {
  connectionError,
  type ConnectionFrame,
  type EmbeddedReplicationConnectionState,
} from "./connection";
import type { Runner } from "./runner";
import type { Attributes, Live, Trace } from "./trace";
import type {
  RemoteQueryRefusal,
  RemoteSurface,
  RemotePending,
  RemoteTick,
} from "../storage/types";

export const REMOTE_PULL_DIAGNOSTIC_ERROR =
  "Remote pull result could not be applied. Replication is blocked until the authoritative result changes.";

/**
 * Applies a tick's events: the core has already run the watches its rows and revisions reached,
 * so what remains is the results and refusals the host's hosted subscriptions rerun by key.
 */
export function consumeRemoteTick(tick: RemoteTick, runner: Runner): void {
  runner.turns.write(runner.turns.get() + 1);
  const tables = new Set<string>();
  const keys: string[] = [];
  const refusals: RemoteQueryRefusal[] = [];
  for (const event of tick.events) {
    switch (event.kind) {
      case "row":
        tables.add(event.row.table);
        break;
      case "revision":
        tables.add(event.reroot.table);
        break;
      case "result":
        keys.push(event.key);
        break;
      case "refusal":
        refusals.push(event.refusal);
        break;
      default:
        break;
    }
  }
  if (tables.size) runner.trace.change("remote", [...tables]);
  if (keys.length || refusals.length) runner.rerun(keys, refusals);
}

/** The diagnostics `tick` reports, in order, those a later turn already cleared included. */
export function remoteDiagnostics(tick: RemoteTick): string[] {
  return tick.events.flatMap((event) => (event.kind === "diagnostic" ? [event.error] : []));
}

/** The diagnostic the latest turn of `tick` holds the connection in, if any. */
export function remotePullError(tick: RemoteTick): string | undefined {
  if (tick.pullDiagnostics === 0) return undefined;
  return remoteDiagnostics(tick).at(-1) ?? REMOTE_PULL_DIAGNOSTIC_ERROR;
}

export function remotePendingIsEmpty(pending: RemotePending | undefined): boolean {
  return (
    pending !== undefined &&
    pending.inflight === 0 &&
    pending.mutations === 0 &&
    pending.scope === 0 &&
    pending.settlements === 0 &&
    pending.uploads === 0
  );
}

interface ReplicationOptions {
  paused?: () => boolean;
  fresh?: () => boolean;
  terminal?: (error: unknown) => boolean;
  /**
   * Runs on the attached session ahead of each pull and fails as a pull does: what it asks of the
   * deployment waits on the session, which paces its own reconnects and says when one lands.
   */
  admit?: () => Promise<void>;
  /** Called once the loop has stopped on a terminal error, after that error was reported. */
  ended?: (error: unknown) => void;
}

/**
 * The pull loop against one remote surface. A local commit, a remote wake, a scope write or a
 * tick the session delivered schedules a pull. A pull that fails, or reports a diagnostic, waits
 * for the next of those: the session it runs on reconnects and says so, as Convex's client
 * resends once its socket opens. An attach that failed, which leaves no session to say anything,
 * is asked again at once: the core holds its start while the network is down and until its
 * reconnect clock lets it. A refused query is reported on its own watch, never here.
 */
export class Replication {
  /** `idle` waits for a wake; `pull` has one in flight; `stopped` is terminal. */
  state: "idle" | "pull" | "stopped" = "idle";
  private woken = false;
  private wakes = 0;
  private progress = true;
  /** Uploads the last turn left queued; a turn that drained some runs again for the rest. */
  private uploads = Number.POSITIVE_INFINITY;
  private queued = false;
  private turn: Promise<void> | undefined;
  private attempt = 0;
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
        if (commit.source === "local") this.wake(true);
      }),
      runner.remote?.wake?.subscribe(() => this.wake()),
    ];
    this.frame({ status: "starting" });
    queueMicrotask(() => this.run());
  }

  wake(progress = false): void {
    this.wakes++;
    if (progress) this.progress = true;
    if (this.state === "stopped" || this.paused()) return;
    if (this.state === "pull") {
      this.woken = true;
      return;
    }
    this.schedule();
  }

  /** Consumes a tick the remote surface delivered outside the pull loop. */
  tick(tick: RemoteTick): void {
    if (this.state === "stopped") return;
    describe(this.runner.trace, tick, () => this.settle(tick));
    if (tick.reconnected) this.wake();
  }

  /** Stops the loop; resolves once the turn in flight, if any, has settled. */
  stop(): Promise<void> {
    this.state = "stopped";
    if (this.remote.scope.write === this.hookedWrite) this.remote.scope.write = this.scopeWrite;
    for (const stop of this.stops) stop?.();
    this.frame({ status: "closed" });
    return this.turn ?? Promise.resolve();
  }

  private readonly paused = () => this.options.paused?.() === true;
  private readonly stale = () => this.options.fresh?.() === false;

  private frame(next: EmbeddedReplicationConnectionState, tick?: RemoteTick): void {
    this.reported = next;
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

  private schedule(): void {
    if (this.state === "stopped" || this.paused() || this.queued) return;
    this.queued = true;
    queueMicrotask(() => {
      this.queued = false;
      this.run();
    });
  }

  private run(): void {
    if (this.state !== "idle" || this.paused()) return;
    this.state = "pull";
    this.woken = false;
    const progress = this.progress;
    this.progress = false;
    this.attempt += 1;
    let again = false;
    const requestedWakes = this.wakes;
    this.wakes = 0;
    let attached = false;
    const live = this.runner.trace.open("remote.tick", {
      attempt: this.attempt,
      wake_count: requestedWakes,
    });
    this.turn = this.identity()
      .then(async () => {
        attached = true;
        await this.options.admit?.();
        return this.remote.pull(progress);
      })
      .then((tick) => {
        if (this.stale()) return;
        if (this.runner.trace.observed) {
          live.set(tickAttributes(tick));
          tickEvents(tick, live);
        }
        if (this.state !== "stopped") this.settle(tick);
        if (tick.connected === false && progress) this.progress = true;
        // A turn drains a bounded number of uploads, and a replay naming a file waits for its
        // upload: while a turn shrinks the queue, the next one takes up the rest.
        const uploads = tick.pending?.uploads ?? 0;
        const drained = uploads > 0 && uploads < this.uploads;
        this.uploads = uploads > 0 ? uploads : Number.POSITIVE_INFINITY;
        if (uploads > 0) this.progress = true;
        again = drained;
      })
      .catch((error: unknown) => {
        if (this.stale()) return;
        if (progress) this.progress = true;
        if (this.options.terminal?.(error) === true) {
          this.state = "stopped";
          this.frame(this.failed(error));
          this.runner.trace.close(live, error);
          this.options.ended?.(error);
          return;
        }
        if (this.paused()) {
          this.frame({ status: "offline" });
          this.runner.trace.close(live, error);
          return;
        }
        this.frame(this.failed(error));
        this.runner.trace.close(live, error);
        again = !attached;
      })
      .finally(() => {
        this.runner.trace.close(live);
        if (this.state === "pull") this.state = "idle";
        if (this.woken || again) this.schedule();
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
    stale: tick.stale,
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
          rows: settlement.rows,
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
