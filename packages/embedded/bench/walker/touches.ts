const COUNTED = ["set", "add", "delete"] as const;
const ITERATORS = ["entries", "keys", "values", Symbol.iterator] as const;

/**
 * Counts the elements every `Map` and `Set` touches while it is open: each `set`, `add` and
 * `delete`, and each step of an iteration, the copy `new Map(map)` and a spread of one included.
 * The prototypes are patched, so the count is the process's: a gate opens it around the
 * operations it measures alone.
 */
export class Touches {
  count = 0;
  readonly #restore: (() => void)[] = [];

  constructor() {
    const tally = (): void => {
      this.count += 1;
    };
    for (const prototype of [Map.prototype, Set.prototype]) {
      for (const name of [...COUNTED, ...ITERATORS]) {
        const held: unknown = Reflect.get(prototype, name);
        if (typeof held !== "function") continue;
        const counted = COUNTED.some((verb) => verb === name)
          ? function (this: unknown, ...args: unknown[]): unknown {
              tally();
              return Reflect.apply(held, this, args);
            }
          : function* (this: unknown): Generator<unknown> {
              const inner: Iterator<unknown> = Reflect.apply(held, this, []);
              for (let step = inner.next(); step.done !== true; step = inner.next()) {
                tally();
                yield step.value;
              }
            };
        Reflect.set(prototype, name, counted);
        this.#restore.push(() => Reflect.set(prototype, name, held));
      }
    }
  }

  close(): void {
    for (const undo of this.#restore.splice(0).reverse()) undo();
  }
}
