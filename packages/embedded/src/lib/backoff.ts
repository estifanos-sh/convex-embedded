/**
 * A retry's wait: `base` doubled for each attempt before it, never past `cap`. A retry only asks
 * again, so what it decides never depends on how long it waited.
 */
export class Backoff {
  constructor(
    readonly base: number,
    readonly cap: number,
  ) {}

  wait(attempt: number): number {
    return Math.min(this.cap, this.base * 2 ** Math.min(attempt, 30));
  }
}
