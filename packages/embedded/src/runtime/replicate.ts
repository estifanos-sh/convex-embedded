/**
 * The shared remote replication schedule.
 *
 * @remarks
 * One loop drives every runtime that has a remote actor. What differs between hosts is not the
 * schedule but the concerns around it — network gating, watchdog bracketing, incarnation fencing,
 * and which failures are terminal — which arrive as {@link RemoteLoopOptions}.
 *
 * @packageDocumentation
 */
import { EmbeddedClientRetiredError, errorMessage } from "../lib/error";
import { getTimerTime } from "../lib/time";
import { REMOTE_CLIENT_RETIRED_PREFIX, RotationBreaker } from "./retirement";
import { consumeRemoteTick, remotePendingIsEmpty, REMOTE_PULL_DIAGNOSTIC_ERROR } from "./rev";
import type { DiagnosticEvent, EmbeddedRemoteEvent } from "./events";
import type { Runner } from "./runner";
import type { RemoteMutationSettlement, RemoteSurface, RemoteTick } from "../storage/types";

/** How long a failed replication turn waits before the next attempt, and its ceiling. */
export const REMOTE_REPLICATE_ERROR_DELAY_MS = 5_000;
export const REMOTE_REPLICATE_ERROR_MAX_DELAY_MS = 60_000;

/**
 * Host concerns the shared loop cannot derive from the remote surface itself.
 *
 * @internal
 */
export interface RemoteLoopOptions {
  /**
   * Suppresses every schedule, wake and turn while it holds, and reports a failure taken under it
   * as `offline` rather than as a retryable error.
   *
   * @remarks
   * Browser only. Its input is `navigator.onLine`, which node, bun and expo have no equivalent of.
   * Their only other suspension is teardown, and teardown there is {@link RemoteLoopControl.stop},
   * which ends the loop rather than holding it.
   */
  paused?: () => boolean;
  /**
   * Abandons a turn whose result belongs to a superseded remote incarnation.
   *
   * @remarks
   * Browser only. The worker retires a client by tearing its loop down and starting another, so two
   * incarnations overlap and a turn has to say which one it belongs to. The native client owns one
   * loop for the life of an open store and rotates a retired client in band — inside that loop's own
   * failure handler, awaited before the next turn — so it has no second incarnation to be stale
   * against.
   */
  fresh?: () => boolean;
  /**
   * Reports a failure the loop must stop on instead of retrying.
   *
   * @remarks
   * Every host supplies this. A deployment whose wire contract the client cannot speak refuses every
   * turn identically, so retrying it forever spends the device and never reports.
   */
  terminal?: (error: unknown) => boolean;
  /**
   * Brackets each turn for a host watchdog.
   *
   * @remarks
   * Browser only. The watchdog is `StoreRecovery`, whose unit of failure is the WASM store instance
   * a hung promise can pin in the worker's linear memory. Node, bun and expo drive the same store
   * through a native binding on real threads and have no such instance to arm a lane against.
   */
  lifecycle?: { active: () => void; settled: () => void };
}

/** @internal */
export interface RemoteLoopControl {
  stop: () => void;
  /** `immediate` clears any error backoff so the next turn runs without waiting it out. */
  wake: (immediate?: boolean) => void;
}

export function startRemoteLoop(
  remote: RemoteSurface,
  runner: Runner,
  ensureIdentity: () => Promise<void>,
  emit: (event: DiagnosticEvent, tick?: RemoteTick) => void,
  rotateRetiredClient?: () => Promise<void>,
  publishSettlements?: (settlements: readonly RemoteMutationSettlement[]) => void,
  options?: RemoteLoopOptions,
): RemoteLoopControl {
  if (!remote.pull) return { stop: () => undefined, wake: () => undefined };
  let stopped = false;
  let running = false;
  let wakePending = false;
  let nextAllowedRunAt = 0;
  let immediateRetry = false;
  const rotationBreaker = new RotationBreaker();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let microtaskPending = false;
  let attempt = 0;
  let consecutiveErrors = 0;
  let pullDiagnostic: string | undefined;
  const paused = () => options?.paused?.() === true;
  const stale = () => options?.fresh?.() === false;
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
  const wake = () => {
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
  const scopeWrite = scope?.write.bind(scope);
  let scheduledScopeWrite:
    | ((next: Parameters<NonNullable<typeof scopeWrite>>[0]) => Promise<void>)
    | undefined;
  if (scope && scopeWrite) {
    scheduledScopeWrite = async (next) => {
      await scopeWrite(next);
      wake();
    };
    scope.write = scheduledScopeWrite;
  }
  const unsubscribeEvents = runner.subscribeEvents?.((event) => {
    if (event.type === "data" && event.source === "local") wake();
  });
  const unsubscribeRemoteWake = runner.remote?.wake?.subscribe(wake);
  const run = () => {
    if (stopped || running || paused() || !remote.pull) return;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    running = true;
    wakePending = false;
    attempt += 1;
    options?.lifecycle?.active();
    let nextDelay: number | undefined;
    void ensureIdentity()
      .then(() => remote.pull!(true))
      .then((tick) => {
        if (stale()) return;
        nextAllowedRunAt = 0;
        consecutiveErrors = 0;
        immediateRetry = false;
        if (tick.pullSnapshots > 0) pullDiagnostic = undefined;
        if (tick.pullDiagnostics > 0) {
          pullDiagnostic = tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR;
        }
        if (!stopped) {
          consumeRemoteTick(tick, runner, emit);
        }
        const publish = () => {
          if (!stopped) publishSettlements?.(tick.settlements);
        };
        // The native actor owns websocket ingress after this bounded wake turn. JavaScript enters
        // it again only for new local durable work or a changed authored-query scope.
        const delay = wakePending ? 0 : undefined;
        if (pullDiagnostic) {
          emit(
            {
              at: getTimerTime(),
              attempt,
              error: pullDiagnostic,
              ...(delay === undefined ? {} : { nextRunAt: getTimerTime() + delay }),
              status: "error",
              tick: toRemoteEventTick(tick),
              type: "remote",
            },
            tick,
          );
          publish();
          nextDelay = delay;
          return;
        }
        if (tick.connected === false) {
          emit(
            {
              at: getTimerTime(),
              attempt,
              status: "offline",
              tick: toRemoteEventTick(tick),
              type: "remote",
            },
            tick,
          );
          publish();
          nextDelay = delay;
          return;
        }
        if (tick.connected === true) {
          emit(
            {
              at: getTimerTime(),
              attempt,
              status: remotePendingIsEmpty(tick.pending) ? "idle" : "connected",
              tick: toRemoteEventTick(tick),
              type: "remote",
            },
            tick,
          );
          publish();
          nextDelay = delay;
          return;
        }
        emit(
          {
            at: getTimerTime(),
            attempt,
            ...(delay === undefined ? {} : { nextRunAt: getTimerTime() + delay }),
            status: remotePendingIsEmpty(tick.pending) ? "idle" : "tick",
            tick: toRemoteEventTick(tick),
            type: "remote",
          },
          tick,
        );
        publish();
        nextDelay = delay;
      })
      .catch(async (error: unknown) => {
        if (stale()) return;
        let failure = error;
        if (rotateRetiredClient && errorMessage(error).startsWith(REMOTE_CLIENT_RETIRED_PREFIX)) {
          const retired = errorMessage(new EmbeddedClientRetiredError());
          if (rotationBreaker.record(getTimerTime())) {
            stopped = true;
            emit({ at: getTimerTime(), attempt, error: retired, status: "error", type: "remote" });
            return;
          }
          emit({ at: getTimerTime(), attempt, error: retired, status: "error", type: "remote" });
          try {
            await rotateRetiredClient();
            nextAllowedRunAt = 0;
            consecutiveErrors = 0;
            nextDelay = 0;
            return;
          } catch (rotationError) {
            failure = rotationError;
          }
        }
        if (options?.terminal?.(failure) === true) {
          stopped = true;
          emit({
            at: getTimerTime(),
            attempt,
            error: errorMessage(failure),
            status: "error",
            type: "remote",
          });
          return;
        }
        // A failure taken while the host is paused is that pause, not a fault to back off from.
        if (paused()) {
          immediateRetry = false;
          nextAllowedRunAt = 0;
          consecutiveErrors = 0;
          emit({
            at: getTimerTime(),
            attempt,
            error: errorMessage(failure),
            status: "offline",
            type: "remote",
          });
          return;
        }
        const retryImmediately = immediateRetry;
        immediateRetry = false;
        consecutiveErrors += 1;
        const delay = retryImmediately
          ? 0
          : Math.min(
              REMOTE_REPLICATE_ERROR_DELAY_MS * 2 ** (consecutiveErrors - 1),
              REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
            );
        nextAllowedRunAt = getTimerTime() + delay;
        emit({
          at: getTimerTime(),
          attempt,
          error: errorMessage(failure),
          nextRunAt: getTimerTime() + delay,
          status: "error",
          type: "remote",
        });
        nextDelay = delay;
      })
      .finally(() => {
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
  emit({ at: getTimerTime(), attempt, status: "started", type: "remote" });
  queueMicrotask(run);
  return {
    stop: () => {
      stopped = true;
      if (timer !== undefined) clearTimeout(timer);
      if (scope && scopeWrite && scope.write === scheduledScopeWrite) scope.write = scopeWrite;
      unsubscribeEvents?.();
      unsubscribeRemoteWake?.();
      emit({ at: getTimerTime(), attempt, status: "closed", type: "remote" });
    },
    wake: wakeNow,
  };
}

/** Project a native tick into the observability event shape. @internal */
export function toRemoteEventTick(tick: RemoteTick): NonNullable<EmbeddedRemoteEvent["tick"]> {
  const { settlements: _settlements, ...diagnostic } = tick;
  return { ...diagnostic, retainedRevisions: diagnostic.retainedRevisions.length };
}
