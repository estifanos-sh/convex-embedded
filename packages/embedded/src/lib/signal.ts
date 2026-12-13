import { reportListenerError } from "./error";
import { record } from "./record";
import type { Signal as Observable } from "../../../../docs/engineering/shape.yaml";

export type Listener<T> = (value: T) => void;

/** {@link Observable} */
export type Source<T> = Pick<Signal<T>, "subscribe">;

/** {@link Observable} */
type Flush<T> = { kind: "idle" } | { kind: "queued"; listeners: Set<Listener<T>>; seen: T };

// docs/engineering/shape.yaml, Signal
/** {@link Observable} */
export class Signal<T> {
  private readonly listeners = new Set<Listener<T>>();
  private flush: Flush<T> = { kind: "idle" };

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
      if (this.flush.kind === "queued") this.flush.listeners.delete(listener);
    };
  }

  // docs/spec/sync/status.yaml, Listener
  write(next: T): void {
    if (same(this.value, next)) return;
    const seen = this.value;
    this.value = next;
    if (!this.deferred) return deliver([...this.listeners], next);
    if (this.flush.kind === "queued") {
      for (const listener of this.listeners) this.flush.listeners.add(listener);
      return;
    }
    if (this.listeners.size === 0) return;
    this.flush = { kind: "queued", listeners: new Set(this.listeners), seen };
    queueMicrotask(() => this.drain());
  }

  private drain(): void {
    const { flush } = this;
    this.flush = { kind: "idle" };
    if (flush.kind === "idle") return;
    if (same(flush.seen, this.value)) {
      this.value = flush.seen;
      return;
    }
    deliver([...flush.listeners], this.value);
  }
}

function same(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (a instanceof Date) return b instanceof Date && Object.is(a.getTime(), b.getTime());
  const left = list(a);
  if (left !== undefined) {
    const right = list(b);
    return (
      right !== undefined &&
      left.length === right.length &&
      left.every((item, at) => same(item, right[at]))
    );
  }
  const before = plain(a);
  const after = plain(b);
  if (before === undefined || after === undefined) return false;
  const keys = Object.keys(before);
  return (
    keys.length === Object.keys(after).length &&
    keys.every((key) => Object.hasOwn(after, key) && same(before[key], after[key]))
  );
}

function list(value: unknown): readonly unknown[] | undefined {
  return Array.isArray(value) ? value : undefined;
}

/** {@link Observable} */
function plain(value: unknown): Record<string, unknown> | undefined {
  const found = record(value);
  if (found === undefined) return undefined;
  const prototype: unknown = Object.getPrototypeOf(found);
  return prototype === Object.prototype || prototype === null ? found : undefined;
}

function deliver<T>(listeners: Listener<T>[], value: T): void {
  for (const listener of listeners) {
    try {
      listener(value);
    } catch (error) {
      reportListenerError(error);
    }
  }
}
