import { errorMessage } from "../lib/error";
import { getTimerTime } from "../lib/time";
import { consumeRemoteTick, remotePendingIsEmpty, REMOTE_PULL_DIAGNOSTIC_ERROR } from "./rev";
import {
  connectionError,
  type ConnectionFrame,
  type EmbeddedReplicationConnectionState,
} from "./connection";
import type { Runner } from "./runner";
import type { Attributes, Live, Trace } from "./trace";
import type { RemoteSurface, RemoteTick } from "../storage/types";

export const REMOTE_REPLICATE_ERROR_DELAY_MS = 5_000;
export const REMOTE_REPLICATE_ERROR_MAX_DELAY_MS = 60_000;

export interface RemoteLoopOptions {
  paused?: () => boolean;
  fresh?: () => boolean;
  terminal?: (error: unknown) => boolean;
  lifecycle?: { active: () => void; settled: () => void };
}

export interface RemoteLoopControl {
  stop: () => void;
  wake: (immediate?: boolean) => void;
  /** Consumes a tick the remote surface delivered outside the pull loop. */
  tick: (tick: RemoteTick) => void;
}

export function startRemoteLoop(
  remote: RemoteSurface,
  runner: Runner,
  ensureIdentity: () => Promise<void>,
  connection: (frame: ConnectionFrame, tick?: RemoteTick) => void,
  options?: RemoteLoopOptions,
): RemoteLoopControl {
  const trace = runner.trace;
  let stopped = false;
  let running = false;
  let wakePending = false;
  let wakeCount = 0;
  let localProgressPending = true;
  let nextAllowedRunAt = 0;
  let immediateRetry = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let microtaskPending = false;
  let attempt = 0;
  let consecutiveErrors = 0;
  let pullError: EmbeddedReplicationConnectionState | undefined;
  let replication: EmbeddedReplicationConnectionState = { status: "starting" };
  const paused = () => options?.paused?.() === true;
  const stale = () => options?.fresh?.() === false;
  const frame = (next: EmbeddedReplicationConnectionState, tick?: RemoteTick): void => {
    replication = next;
    connection({ replication: next }, tick);
  };
  const online = (tick: RemoteTick): EmbeddedReplicationConnectionState => {
    if (remotePendingIsEmpty(tick.pending)) return { status: "online", sync: "idle" };
    if (tick.pending !== undefined) return { status: "online", sync: "queued" };
    return replication.status === "online" ? replication : { status: "online", sync: "queued" };
  };
  const failed = (error: unknown): EmbeddedReplicationConnectionState =>
    errorMessage(error).includes("remote command channel closed") && pullError
      ? pullError
      : { status: "error", error: connectionError(error, "EMBEDDED_REPLICATION") };
  // The pull error sticks while any subscription stays refused; every tick in between reports it.
  const settle = (tick: RemoteTick): void => {
    if (tick.pullDiagnostics === 0 && tick.pending?.refused === 0) pullError = undefined;
    if (tick.pullDiagnostics > 0) {
      pullError = {
        status: "error",
        error: connectionError(
          tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR,
          "EMBEDDED_REPLICATION",
        ),
      };
    }
    consumeRemoteTick(tick, runner);
    if (pullError) frame(pullError, tick);
    else if (tick.connected === false) frame({ status: "offline" }, tick);
    else if (
      tick.connected === true ||
      remotePendingIsEmpty(tick.pending) ||
      replication.status !== "offline"
    ) {
      frame(online(tick), tick);
    } else {
      connection({}, tick);
    }
  };
  const schedule = (delay: number) => {
    if (stopped || paused()) return;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    if (delay <= 0) {
      if (microtaskPending) return;
      microtaskPending = true;
      queueMicrotask(() => {
        microtaskPending = false;
        run();
      });
      return;
    }
    timer = setTimeout(run, delay);
  };
  const wake = (localProgress = false) => {
    wakeCount++;
    if (localProgress) localProgressPending = true;
    if (stopped || paused()) return;
    if (running) {
      wakePending = true;
      return;
    }
    schedule(Math.max(0, nextAllowedRunAt - getTimerTime()));
  };
  const wakeNow = (immediate = false) => {
    if (immediate) {
      nextAllowedRunAt = 0;
      consecutiveErrors = 0;
      immediateRetry = true;
    }
    wake();
  };
  const scope = remote.scope;
  const scopeWrite = scope.write.bind(scope);
  const scheduledScopeWrite: typeof scopeWrite = async (next) => {
    await scopeWrite(next);
    wake();
  };
  scope.write = scheduledScopeWrite;
  const unsubscribeChanges = runner.changes.subscribe((_, source) => {
    if (source === "local") wake(true);
  });
  const unsubscribeRemoteWake = runner.remote?.wake?.subscribe(wake);
  const backoff = (): number =>
    Math.min(
      REMOTE_REPLICATE_ERROR_DELAY_MS * 2 ** (consecutiveErrors - 1),
      REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
    );
  const run = () => {
    if (stopped || running || paused()) return;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    running = true;
    wakePending = false;
    const localProgress = localProgressPending;
    localProgressPending = false;
    attempt += 1;
    options?.lifecycle?.active();
    let nextDelay: number | undefined;
    const requestedWakes = wakeCount;
    wakeCount = 0;
    const live = trace.open("remote.tick", { attempt, wake_count: requestedWakes });
    void ensureIdentity()
      .then(() => remote.pull(localProgress))
      .then((tick) => {
        if (stale()) return;
        immediateRetry = false;
        live.set(tickAttributes(tick));
        tickEvents(tick, live);
        if (!stopped) settle(tick);
        const delay = wakePending ? 0 : undefined;
        // A refusal is reported on the tick it happens and then held by the driver, which pulls
        // everything else as before. Only the reporting tick backs off; a loop that kept backing
        // off for a held refusal would starve every other subscription of its results.
        if (tick.pullDiagnostics > 0 && pullError) {
          if (localProgress) localProgressPending = true;
          consecutiveErrors += 1;
          const retryDelay = backoff();
          nextAllowedRunAt = getTimerTime() + retryDelay;
          live.set({ next_run_at: nextAllowedRunAt });
          nextDelay = retryDelay;
          return;
        }
        nextAllowedRunAt = 0;
        consecutiveErrors = 0;
        if (tick.connected === false && localProgress) localProgressPending = true;
        if (tick.connected === undefined && delay !== undefined) {
          live.set({ next_run_at: getTimerTime() + delay });
        }
        nextDelay = delay;
      })
      .catch((error: unknown) => {
        if (stale()) return;
        if (localProgress) localProgressPending = true;
        if (options?.terminal?.(error) === true) {
          stopped = true;
          frame(failed(error));
          trace.close(live, error);
          return;
        }
        if (paused()) {
          immediateRetry = false;
          nextAllowedRunAt = 0;
          consecutiveErrors = 0;
          frame({ status: "offline" });
          trace.close(live, error);
          return;
        }
        const retryImmediately = immediateRetry;
        immediateRetry = false;
        consecutiveErrors += 1;
        const delay = retryImmediately ? 0 : backoff();
        nextAllowedRunAt = getTimerTime() + delay;
        live.set({ next_run_at: nextAllowedRunAt });
        frame(failed(error));
        trace.close(live, error);
        nextDelay = delay;
      })
      .finally(() => {
        trace.close(live);
        running = false;
        options?.lifecycle?.settled();
        if (paused()) return;
        if (wakePending) {
          schedule(Math.max(0, nextAllowedRunAt - getTimerTime()));
        } else if (nextDelay !== undefined) {
          schedule(nextDelay);
        }
      });
  };
  frame({ status: "starting" });
  queueMicrotask(run);
  return {
    stop: () => {
      stopped = true;
      if (timer !== undefined) clearTimeout(timer);
      if (scope.write === scheduledScopeWrite) scope.write = scopeWrite;
      unsubscribeChanges();
      unsubscribeRemoteWake?.();
      frame({ status: "closed" });
    },
    wake: wakeNow,
    tick: (tick) => {
      if (stopped) return;
      describe(trace, tick, () => settle(tick));
    },
  };
}

/** One closed `remote.tick` span for a tick the surface delivered outside a pull. */
export function describe(trace: Trace, tick: RemoteTick, run?: (live: Live) => void): void {
  const live = trace.open("remote.tick", tickAttributes(tick));
  tickEvents(tick, live);
  run?.(live);
  trace.close(live);
}

/** The pull outcome's own error, kept as an attribute: the span itself completed. */
function pullError(tick: RemoteTick): string | undefined {
  return tick.pullDiagnostics > 0 ? (tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR) : undefined;
}

function tickAttributes(tick: RemoteTick): Attributes {
  return {
    error: pullError(tick),
    "pull.attempted": tick.pullAttempted,
    "pull.changes": tick.pullChangesApplied,
    "pull.snapshots": tick.pullSnapshots,
    "pull.diagnostics": tick.pullDiagnostics,
    "push.attempted": tick.pushAttempted,
    "push.accepted": tick.pushAccepted,
    "push.conflicts": tick.pushConflicts,
    "push.rebases": tick.pushRebases,
    "push.failed": tick.pushFailed,
    "push.error": tick.pushError,
    rows_applied: tick.rowsApplied,
    changed_tables: tick.changedTables,
    received: tick.received,
    sent: tick.sent,
    pushed: tick.pushed,
    retained_revisions: tick.retainedRevisions.length,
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
  for (const reroot of tick.retainedRevisions) {
    live.event("conflict", { table: reroot.table, id: reroot.id, rev: reroot.revId });
  }
  for (const settlement of tick.settlements) {
    live.event("settled", {
      mutation: settlement.mutationId,
      function: settlement.functionName,
      outcome: settlement.outcome,
      hosted_ms: settlement.hostedMs,
      ...(settlement.outcome === "applied"
        ? {}
        : { code: settlement.code, cause: settlement.cause?.message }),
    });
  }
}
