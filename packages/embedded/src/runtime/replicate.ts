import { errorMessage } from "../lib/error";
import { getTimerTime } from "../lib/time";
import { consumeRemoteTick, remotePendingIsEmpty, REMOTE_PULL_DIAGNOSTIC_ERROR } from "./rev";
import type { DiagnosticEvent, EmbeddedRemoteEvent } from "./events";
import type { Runner } from "./runner";
import type { RemoteMutationSettlement, RemoteSurface, RemoteTick } from "../storage/types";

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
}

export function startRemoteLoop(
  remote: RemoteSurface,
  runner: Runner,
  ensureIdentity: () => Promise<void>,
  emit: (event: DiagnosticEvent, tick?: RemoteTick) => void,
  publishSettlements?: (settlements: readonly RemoteMutationSettlement[]) => void,
  options?: RemoteLoopOptions,
): RemoteLoopControl {
  let stopped = false;
  let running = false;
  let wakePending = false;
  let wakeCount = 0;
  let localProgressWakeCount = 0;
  let localProgressPending = true;
  let nextAllowedRunAt = 0;
  let immediateRetry = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let microtaskPending = false;
  let attempt = 0;
  let consecutiveErrors = 0;
  let pullDiagnostic: string | undefined;
  let pullStartedAt = 0;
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
  const emitRemote = (event: EmbeddedRemoteEvent, tick?: RemoteTick): void => {
    const requestedWakes = wakeCount;
    const localWakes = localProgressWakeCount;
    wakeCount = 0;
    localProgressWakeCount = 0;
    emit(
      {
        ...event,
        ...(tick === undefined ? {} : { durationMs: getTimerTime() - pullStartedAt }),
        ...(requestedWakes === 0 ? {} : { wakeCount: requestedWakes }),
        ...(localWakes === 0 ? {} : { localProgressWakeCount: localWakes }),
      },
      tick,
    );
  };
  const wake = (localProgress = false) => {
    wakeCount++;
    if (localProgress) {
      localProgressWakeCount++;
      localProgressPending = true;
    }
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
  const unsubscribeEvents = runner.subscribeEvents?.((event) => {
    if (event.type === "data" && event.source === "local") wake(true);
  });
  const unsubscribeRemoteWake = runner.remote?.wake?.subscribe(wake);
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
    pullStartedAt = getTimerTime();
    void ensureIdentity()
      .then(() => remote.pull(localProgress))
      .then((tick) => {
        if (stale()) return;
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
        const delay = wakePending ? 0 : undefined;
        if (pullDiagnostic) {
          if (localProgress) localProgressPending = true;
          consecutiveErrors += 1;
          const retryDelay = Math.min(
            REMOTE_REPLICATE_ERROR_DELAY_MS * 2 ** (consecutiveErrors - 1),
            REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
          );
          nextAllowedRunAt = getTimerTime() + retryDelay;
          emitRemote(
            {
              at: getTimerTime(),
              attempt,
              error: pullDiagnostic,
              nextRunAt: nextAllowedRunAt,
              status: "error",
              tick: toRemoteEventTick(tick),
              type: "remote",
            },
            tick,
          );
          publish();
          nextDelay = retryDelay;
          return;
        }
        nextAllowedRunAt = 0;
        consecutiveErrors = 0;
        if (tick.connected === false) {
          if (localProgress) localProgressPending = true;
          emitRemote(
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
          emitRemote(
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
        emitRemote(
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
        if (localProgress) localProgressPending = true;
        let failure = error;
        if (options?.terminal?.(failure) === true) {
          stopped = true;
          emitRemote({
            at: getTimerTime(),
            attempt,
            error: errorMessage(failure),
            status: "error",
            type: "remote",
          });
          return;
        }
        if (paused()) {
          immediateRetry = false;
          nextAllowedRunAt = 0;
          consecutiveErrors = 0;
          emitRemote({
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
        emitRemote({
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
      if (scope.write === scheduledScopeWrite) scope.write = scopeWrite;
      unsubscribeEvents?.();
      unsubscribeRemoteWake?.();
      emit({ at: getTimerTime(), attempt, status: "closed", type: "remote" });
    },
    wake: wakeNow,
  };
}

export function toRemoteEventTick(tick: RemoteTick): NonNullable<EmbeddedRemoteEvent["tick"]> {
  const { settlements: _settlements, ...diagnostic } = tick;
  return { ...diagnostic, retainedRevisions: diagnostic.retainedRevisions.length };
}
