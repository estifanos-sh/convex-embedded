type MonotonicClock = {
  now(): number;
};

/**
 * Deferred execution and monotonic time for the whole package.
 *
 * @remarks
 * Every timer goes through one object so a test can drive time instead of waiting for it. A
 * suite that installs a virtual scheduler advances a queue; nothing sleeps, an interleaving is
 * chosen rather than raced for, and a failing run reproduces from its seed. Reading elapsed time
 * through the same object is what keeps the two consistent — a virtual timer firing against a
 * real `performance.now()` would report durations that never elapsed.
 *
 * @internal
 */
export interface EmbeddedScheduler {
  /** Monotonic milliseconds. */
  now(): number;
  /** Runs `run` after at least `delayMs`. The returned cancel is safe to call more than once. */
  wait(delayMs: number, run: () => void): () => void;
  /** Runs `run` every `everyMs` until the returned cancel is called. */
  repeat(everyMs: number, run: () => void): () => void;
}

function platformScheduler(): EmbeddedScheduler {
  return {
    now: () => (globalThis as { performance: MonotonicClock }).performance.now(),
    wait(delayMs, run) {
      const timer = setTimeout(run, delayMs);
      return () => clearTimeout(timer);
    },
    repeat(everyMs, run) {
      const timer = setInterval(run, everyMs);
      return () => clearInterval(timer);
    },
  };
}

let active: EmbeddedScheduler = platformScheduler();

/** The scheduler every deferred callback and elapsed-time read goes through. @internal */
export function getScheduler(): EmbeddedScheduler {
  return active;
}

/**
 * Installs a scheduler and returns the restore.
 *
 * @remarks
 * Module state rather than a threaded parameter: a timer outlives the call that armed it, so a
 * scoped shim of the kind `withEntropy` uses cannot cover one. The restore must run in a
 * `finally` so a failing test does not leak a virtual clock into the next one.
 *
 * @internal
 */
export function setScheduler(next: EmbeddedScheduler): () => void {
  const previous = active;
  active = next;
  return () => {
    active = previous;
  };
}

/**
 * Monotonic milliseconds for elapsed-time measurement.
 *
 * @remarks
 * The wall clock is never trusted anywhere in embedded (contract §1). Absolute time is the storage
 * HLC (`store.clock.read()`); every duration and telemetry timestamp uses this monotonic reading.
 */
export function getTimerTime(): number {
  return active.now();
}

export function getElapsedTime(startedAt: number): number {
  return Math.max(0, Math.trunc(getTimerTime() - startedAt));
}
