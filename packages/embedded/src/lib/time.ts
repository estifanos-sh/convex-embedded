// A replicated handler temporarily replaces Date.now; the host's clock must keep reading time.
const wall = Date.now;

/** Monotonic milliseconds for durations and deadlines. */
export function getTimerTime(): number {
  return globalThis.performance.now();
}

/**
 * Epoch milliseconds for timestamps that leave the process, such as trace spans. Mutation
 * handlers never read this: their time is the store clock, replayed through entropy.
 */
export function getWallTime(): number {
  return wall();
}
