/** Monotonic milliseconds for durations and deadlines. */
export function getTimerTime(): number {
  return globalThis.performance.now();
}

export function getElapsedTime(startedAt: number): number {
  return Math.max(0, Math.trunc(getTimerTime() - startedAt));
}

/**
 * Epoch milliseconds for timestamps that leave the process, such as trace spans. Mutation
 * handlers never read this: their time is the store clock, replayed through entropy.
 */
export function getWallTime(): number {
  return Date.now();
}

export function wait(delayMs: number, run: () => void): () => void {
  const timer = setTimeout(run, delayMs);
  return () => clearTimeout(timer);
}
