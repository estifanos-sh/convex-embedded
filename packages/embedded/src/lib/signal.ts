import { reportListenerError } from "./error";

export type Listener<T> = (value: T) => void;

/** The subscribe side of a signal: what a port exposes to observers. */
export type Source<T> = Pick<Signal<T>, "subscribe">;

/**
 * One observed value. `write` hands the value to every listener; a deferred signal instead hands
 * it once, after the current task, to the listeners present at write time.
 */
export class Signal<T> {
  private readonly listeners = new Set<Listener<T>>();
  private readonly queued = new Set<Listener<T>>();

  constructor(
    private value: T,
    private readonly deferred = false,
  ) {}

  get(): T {
    return this.value;
  }

  get observed(): boolean {
    return this.listeners.size > 0;
  }

  subscribe(listener: Listener<T>): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
      this.queued.delete(listener);
    };
  }

  write(next: T): void {
    this.value = next;
    if (!this.deferred) {
      for (const listener of Array.from(this.listeners)) deliver(listener, next);
      return;
    }
    const idle = this.queued.size === 0;
    for (const listener of this.listeners) this.queued.add(listener);
    if (!idle || this.queued.size === 0) return;
    queueMicrotask(() => {
      const flushed = [...this.queued];
      this.queued.clear();
      for (const listener of flushed) deliver(listener, this.value);
    });
  }
}

function deliver<T>(listener: Listener<T>, value: T): void {
  try {
    listener(value);
  } catch (error) {
    reportListenerError(error);
  }
}
