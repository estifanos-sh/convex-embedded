type MonotonicClock = {
  now(): number;
};

export interface EmbeddedScheduler {
  now(): number;
  wait(delayMs: number, run: () => void): () => void;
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

export function getScheduler(): EmbeddedScheduler {
  return active;
}

/** @internal */
export function setScheduler(next: EmbeddedScheduler): () => void {
  const previous = active;
  active = next;
  return () => {
    active = previous;
  };
}

export function getTimerTime(): number {
  return active.now();
}

export function getElapsedTime(startedAt: number): number {
  return Math.max(0, Math.trunc(getTimerTime() - startedAt));
}
