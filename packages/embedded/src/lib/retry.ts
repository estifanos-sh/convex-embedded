/**
 * The one schedule of waits before asking again what failed: `base` doubled for each failure in
 * a row, never past `cap`, and a success starts it over. A retry only asks again, so what it
 * decides never depends on how long it waited. The defaults are the page law's: 250 ms, doubling
 * to 30 s.
 */
export class Retry {
  #failures = 0;

  constructor(
    readonly base = 250,
    readonly cap = 30_000,
  ) {}

  /** Failures in a row since the last success. */
  get failures(): number {
    return this.#failures;
  }

  /** Counts a failure, answering how long to wait before asking again. */
  fail(): number {
    const wait = Math.min(this.cap, this.base * 2 ** Math.min(this.#failures, 30));
    this.#failures += 1;
    return wait;
  }

  reset(): void {
    this.#failures = 0;
  }
}
