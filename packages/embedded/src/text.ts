import { isSpliceRangeError, isStaleTextBaseError } from "./schema/field";
import { getScheduler } from "./lib/time";
import { base, diff } from "./lib/text";

/**
 * Callbacks and batching limits for a controlled text field.
 *
 * @typeParam R Result returned by one persisted splice.
 * @remarks `write` must apply each splice against the supplied base fingerprint and `extract`
 * must return the authoritative text from its result.
 */
export interface TextFieldOptions<R> {
  /** Reads the latest authoritative text. */
  read: () => string;
  /** Persists one UTF-16 splice against the supplied base fingerprint. */
  write: (splice: { index: number; delete: number; insert: string }, base: string) => Promise<R>;
  /** Extracts the authoritative text from a successful write result. */
  extract: (result: R) => string;
  /** Debounce delay in milliseconds after the latest queued value. @defaultValue `40` */
  delayMs?: number;
  /** Maximum milliseconds a dirty value may wait before it is written. @defaultValue `160` */
  maxLatencyMs?: number;
}

/**
 * A closable, debounced writer for a controlled text value.
 *
 * @remarks `settle()` observes the latest queued value, including writes coalesced after it was
 * called.
 */
export interface TextFieldWriter {
  /** Queues `desired`; it supersedes any not-yet-written desired value. */
  queue(desired: string): void;
  /** Starts the pending write immediately, if one exists. */
  flush(): void;
  /** Resolves after the current queued value is acknowledged or rejects if its write fails. */
  settle(): Promise<void>;
  /** Cancels timers and permanently prevents future writes. */
  close(): void;
  /** Replaces the known authoritative base without scheduling a write. */
  adopt(authoritative: string): void;
  /** Whether the desired text differs from the last authoritative value. */
  readonly isDirty: boolean;
  /** Whether a persistence request is currently in flight or scheduled. */
  readonly isSettling: boolean;
}

const DEFAULT_DELAY_MS = 40;
const DEFAULT_MAX_LATENCY_MS = 160;

/**
 * Creates a controlled text writer that coalesces rapid edits into splice writes.
 *
 * @typeParam R Result returned by the configured persistence callback.
 * @param options Read, write, result-extraction, and batching callbacks.
 * @returns A writer that remains active until `close()`.
 */
export function createTextField<R>(options: TextFieldOptions<R>): TextFieldWriter {
  const read = options.read;
  const runWrite = options.write;
  const extract = options.extract;
  const delayMs = options.delayMs ?? DEFAULT_DELAY_MS;
  const maxLatencyMs = options.maxLatencyMs ?? DEFAULT_MAX_LATENCY_MS;

  let desired = read();
  let baseline = desired;
  let inFlight: Promise<R> | null = null;
  let flushAfterFlight = false;
  let pendingAdopt: string | null = null;
  let errored = false;
  let lastError: Error | undefined;
  let cancelTrailing: (() => void) | undefined;
  let cancelMax: (() => void) | undefined;
  let closed = false;
  const waiters: Array<{ resolve: () => void; reject: (error: Error) => void }> = [];

  function clearTimers(): void {
    cancelTrailing?.();
    cancelMax?.();
    cancelTrailing = undefined;
    cancelMax = undefined;
  }

  function schedule(): void {
    if (closed) return;
    cancelTrailing?.();
    cancelTrailing = getScheduler().wait(delayMs, flush);
    cancelMax ??= getScheduler().wait(maxLatencyMs, flush);
  }

  function converged(): boolean {
    return (
      !errored &&
      inFlight === null &&
      cancelTrailing === undefined &&
      cancelMax === undefined &&
      !flushAfterFlight &&
      baseline === desired
    );
  }

  function notifySettled(): void {
    if (errored) {
      const failure = lastError ?? new Error("text field write failed");
      for (const waiter of waiters.splice(0)) waiter.reject(failure);
      return;
    }
    if (!converged()) return;
    for (const waiter of waiters.splice(0)) waiter.resolve();
  }

  function settleClean(): void {
    baseline = desired;
    clearTimers();
    notifySettled();
  }

  function settleWrite(authoritative: string): void {
    const adopted = pendingAdopt;
    pendingAdopt = null;
    baseline = adopted ?? authoritative;
  }

  function handleError(error: unknown): void {
    if (isStaleTextBaseError(error) || isSpliceRangeError(error)) return;
    errored = true;
    lastError = error instanceof Error ? error : new Error(String(error));
    notifySettled();
  }

  function beginWrite(): void {
    if (desired === baseline) {
      settleClean();
      return;
    }
    const before = read();
    const splice = diff(before, desired);
    if (splice === undefined) {
      settleClean();
      return;
    }
    const task: Promise<R> = base(before).then((fingerprint) => runWrite(splice, fingerprint));
    inFlight = task;
    void task
      .then(
        (result) => {
          if (inFlight === task) settleWrite(extract(result));
        },
        (error: unknown) => {
          if (inFlight === task) handleError(error);
        },
      )
      .finally(() => {
        if (inFlight !== task) return;
        inFlight = null;
        if (errored) {
          flushAfterFlight = false;
          return;
        }
        if (desired === baseline) {
          flushAfterFlight = false;
          notifySettled();
          return;
        }
        if (flushAfterFlight) {
          flushAfterFlight = false;
          beginWrite();
        } else {
          schedule();
        }
      });
  }

  function flush(): void {
    if (closed) return;
    clearTimers();
    if (inFlight !== null) {
      flushAfterFlight = true;
      return;
    }
    errored = false;
    lastError = undefined;
    beginWrite();
  }

  function queue(next: string): void {
    if (closed) return;
    desired = next;
    errored = false;
    lastError = undefined;
    schedule();
  }

  function adopt(authoritative: string): void {
    if (closed) return;
    errored = false;
    lastError = undefined;
    if (inFlight !== null) {
      pendingAdopt = authoritative;
      return;
    }
    const hadPendingEdit = desired !== baseline;
    baseline = authoritative;
    if (!hadPendingEdit) {
      desired = authoritative;
      clearTimers();
      notifySettled();
      return;
    }
    if (desired === baseline) {
      clearTimers();
      notifySettled();
      return;
    }
    schedule();
  }

  function settle(): Promise<void> {
    if (errored) return Promise.reject(lastError ?? new Error("text field write failed"));
    if (converged()) return Promise.resolve();
    return new Promise<void>((resolve, reject) => {
      waiters.push({ resolve: () => resolve(), reject });
    });
  }

  function close(): void {
    if (closed) return;
    closed = true;
    clearTimers();
    inFlight = null;
    flushAfterFlight = false;
    pendingAdopt = null;
    for (const waiter of waiters.splice(0)) waiter.resolve();
  }

  return {
    queue,
    flush,
    settle,
    close,
    adopt,
    get isDirty(): boolean {
      return desired !== baseline;
    },
    get isSettling(): boolean {
      return (
        inFlight !== null ||
        cancelTrailing !== undefined ||
        cancelMax !== undefined ||
        flushAfterFlight
      );
    },
  };
}
