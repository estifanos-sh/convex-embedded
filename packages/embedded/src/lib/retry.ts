import { BACKOFF } from "./limits";

/**
 * Convex's reconnect schedule (`WebSocketManager.nextBackoff` for a close it cannot classify):
 * `BACKOFF.firstMs` doubled for each failure in a row, never past `BACKOFF.longestMs`, then
 * jittered by up to half either way; a success starts it over. The Rust `Retry`
 * (`crates/remote/src/driver/retry.rs`) waits by the same declaration. A retry only asks again,
 * so what it decides never depends on how long it waited.
 */
export class Retry {
  #failures = 0;

  /** Failures in a row since the last success. */
  get failures(): number {
    return this.#failures;
  }

  /** Counts a failure, answering how long to wait before asking again. */
  fail(): number {
    const wait = Math.min(BACKOFF.longestMs, BACKOFF.firstMs * 2 ** Math.min(this.#failures, 30));
    this.#failures += 1;
    return wait + wait * (Math.random() - 0.5);
  }

  reset(): void {
    this.#failures = 0;
  }
}
