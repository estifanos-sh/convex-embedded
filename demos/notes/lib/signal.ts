export class Signal<T> {
  readonly #listeners = new Set<() => void>();
  // A plain field, not a parameter property: the deployment bundler evaluates `title.ts`, which
  // imports this, with Node's strip-only TypeScript.
  #value: T;

  constructor(value: T) {
    this.#value = value;
  }

  readonly get = (): T => this.#value;

  /** Whether anything listens. */
  get observed(): boolean {
    return this.#listeners.size > 0;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  write(next: T): void {
    if (Object.is(next, this.#value)) return;
    this.#value = next;
    for (const listener of this.#listeners) listener();
  }
}
