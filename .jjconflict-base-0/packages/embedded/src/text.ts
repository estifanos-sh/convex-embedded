import { staleText } from "./schema/field";
import { wait } from "./lib/time";
import { diff } from "./lib/text";
import { hashValue } from "./lib/hash";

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
  /** Maximum milliseconds a draft value may wait before it is written. @defaultValue `160` */
  maxLatencyMs?: number;
}

const DEFAULT_DELAY_MS = 40;
const DEFAULT_MAX_LATENCY_MS = 160;

/**
 * A closable, debounced writer for a controlled text value that coalesces rapid edits into
 * splice writes.
 *
 * @typeParam R Result returned by the configured persistence callback.
 * @remarks `settle()` observes the latest queued value, including writes coalesced after it was
 * called. The writer remains active until `close()`.
 */
export class TextField<R> {
  private readonly read: () => string;
  private readonly write: TextFieldOptions<R>["write"];
  private readonly extract: (result: R) => string;
  private readonly delayMs: number;
  private readonly maxLatencyMs: number;
  private desired: string;
  private baseline: string;
  private inFlight: Promise<R> | null = null;
  private flushAfterFlight = false;
  private pendingAdopt: string | null = null;
  private errored = false;
  private lastError: Error | undefined;
  private cancelTrailing: (() => void) | undefined;
  private cancelMax: (() => void) | undefined;
  private closed = false;
  private readonly waiters: Array<{ resolve: () => void; reject: (error: Error) => void }> = [];

  constructor(options: TextFieldOptions<R>) {
    this.read = options.read;
    this.write = options.write;
    this.extract = options.extract;
    this.delayMs = options.delayMs ?? DEFAULT_DELAY_MS;
    this.maxLatencyMs = options.maxLatencyMs ?? DEFAULT_MAX_LATENCY_MS;
    this.desired = this.read();
    this.baseline = this.desired;
  }

  /** Whether the desired text differs from the last authoritative value. */
  get draft(): boolean {
    return this.desired !== this.baseline;
  }

  /** Whether a persistence request is currently in flight or scheduled. */
  get queued(): boolean {
    return (
      this.inFlight !== null ||
      this.cancelTrailing !== undefined ||
      this.cancelMax !== undefined ||
      this.flushAfterFlight
    );
  }

  /** Queues `desired`; it supersedes any not-yet-written desired value. */
  queue(next: string): void {
    if (this.closed) return;
    this.desired = next;
    this.errored = false;
    this.lastError = undefined;
    this.schedule();
  }

  /** Starts the pending write immediately, if one exists. */
  readonly flush = (): void => {
    if (this.closed) return;
    this.clearTimers();
    if (this.inFlight !== null) {
      this.flushAfterFlight = true;
      return;
    }
    this.errored = false;
    this.lastError = undefined;
    this.beginWrite();
  };

  /** Resolves after the current queued value is acknowledged or rejects if its write fails. */
  settle(): Promise<void> {
    if (this.errored) {
      return Promise.reject(this.lastError ?? new Error("text field write failed"));
    }
    if (this.converged()) return Promise.resolve();
    return new Promise<void>((resolve, reject) => {
      this.waiters.push({ resolve: () => resolve(), reject });
    });
  }

  /** Cancels timers and permanently prevents future writes. */
  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.clearTimers();
    this.inFlight = null;
    this.flushAfterFlight = false;
    this.pendingAdopt = null;
    for (const waiter of this.waiters.splice(0)) waiter.resolve();
  }

  /** Replaces the known authoritative base without scheduling a write. */
  adopt(authoritative: string): void {
    if (this.closed) return;
    this.errored = false;
    this.lastError = undefined;
    if (this.inFlight !== null) {
      this.pendingAdopt = authoritative;
      return;
    }
    const hadPendingEdit = this.desired !== this.baseline;
    this.baseline = authoritative;
    if (!hadPendingEdit) {
      this.desired = authoritative;
      this.clearTimers();
      this.notifySettled();
      return;
    }
    if (this.desired === this.baseline) {
      this.clearTimers();
      this.notifySettled();
      return;
    }
    this.schedule();
  }

  private clearTimers(): void {
    this.cancelTrailing?.();
    this.cancelMax?.();
    this.cancelTrailing = undefined;
    this.cancelMax = undefined;
  }

  private schedule(): void {
    if (this.closed) return;
    this.cancelTrailing?.();
    this.cancelTrailing = wait(this.delayMs, this.flush);
    this.cancelMax ??= wait(this.maxLatencyMs, this.flush);
  }

  private converged(): boolean {
    return (
      !this.errored &&
      this.inFlight === null &&
      this.cancelTrailing === undefined &&
      this.cancelMax === undefined &&
      !this.flushAfterFlight &&
      this.baseline === this.desired
    );
  }

  private notifySettled(): void {
    if (this.errored) {
      const failure = this.lastError ?? new Error("text field write failed");
      for (const waiter of this.waiters.splice(0)) waiter.reject(failure);
      return;
    }
    if (!this.converged()) return;
    for (const waiter of this.waiters.splice(0)) waiter.resolve();
  }

  private settleClean(): void {
    this.baseline = this.desired;
    this.clearTimers();
    this.notifySettled();
  }

  private settleWrite(authoritative: string): void {
    const adopted = this.pendingAdopt;
    this.pendingAdopt = null;
    this.baseline = adopted ?? authoritative;
  }

  private handleError(error: unknown): void {
    if (staleText(error)) return;
    this.errored = true;
    this.lastError = error instanceof Error ? error : new Error(String(error));
    this.notifySettled();
  }

  private beginWrite(): void {
    if (this.desired === this.baseline) {
      this.settleClean();
      return;
    }
    const before = this.read();
    const splice = diff(before, this.desired);
    if (splice === undefined) {
      this.settleClean();
      return;
    }
    const task: Promise<R> = hashValue(before).then((fingerprint) =>
      this.write(splice, fingerprint),
    );
    this.inFlight = task;
    void task
      .then(
        (result) => {
          if (this.inFlight === task) this.settleWrite(this.extract(result));
        },
        (error: unknown) => {
          if (this.inFlight === task) this.handleError(error);
        },
      )
      .finally(() => {
        if (this.inFlight !== task) return;
        this.inFlight = null;
        if (this.errored) {
          this.flushAfterFlight = false;
          return;
        }
        if (this.desired === this.baseline) {
          this.flushAfterFlight = false;
          this.notifySettled();
          return;
        }
        if (this.flushAfterFlight) {
          this.flushAfterFlight = false;
          this.beginWrite();
        } else {
          this.schedule();
        }
      });
  }
}
