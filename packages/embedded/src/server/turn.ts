import { caught, hostedError } from "../lib/error";
import { paged } from "../runtime/context/values";
import type { Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Convex } from "../../../../docs/spec/errors/names.yaml";

/** {@link Serial} */
const CALLS: ReadonlySet<PropertyKey> = new Set([
  "get",
  "collect",
  "take",
  "first",
  "unique",
  "paginate",
  "next",
  "return",
  "insert",
  "patch",
  "replace",
  "delete",
]);

/** {@link Serial} */
export class Turn {
  #last: Promise<unknown> = Promise.resolve();
  #queued = 0;
  #settled = false;

  queue<T>(begin: () => Promise<T>): Promise<T> {
    if (this.#settled)
      return Promise.reject(
        hostedError(
          "EMBEDDED_UNSUPPORTED",
          "A call was made after the mutation's handler returned and its calls settled.",
        ),
      );
    this.#queued += 1;
    return new Promise<T>((resolve, reject) => {
      this.#last = this.#last.then(() => {
        const begun = begin();
        begun.then(resolve, (error: unknown) => reject(caught(error)));
        return begun.then(this.#done, this.#done);
      });
    });
  }

  /** {@link Serial} */
  async settle(): Promise<void> {
    for (let last = this.#last; ; last = this.#last) {
      await last;
      if (last === this.#last) break;
    }
    this.#settled = true;
  }

  /** {@link Serial} */
  through<T extends object>(reader: T, tracked: ReadonlySet<PropertyKey> = new Set()): T {
    return new Proxy(reader, {
      get: (target, key) => {
        const held: unknown = Reflect.get(target, key, target);
        if (key === "system" && typeof held === "object" && held !== null)
          return this.through(held);
        if (typeof held !== "function") return held;
        return (...args: unknown[]) => {
          const taken = key === "paginate" ? args.map(paged) : args;
          const made = async () => await Reflect.apply(held, target, taken);
          if (tracked.has(key)) return this.queue(made);
          if (CALLS.has(key)) return this.act(made);
          const next: unknown = Reflect.apply(held, target, taken);
          return typeof next === "object" && next !== null ? this.through(next) : next;
        };
      },
    });
  }

  /** {@link Serial}, {@link Convex} */
  act<T>(work: () => Promise<T>): Promise<T> {
    if (this.#settled || this.#queued > 0) return this.queue(work);
    const made = work();
    const done = made.then(
      () => undefined,
      () => undefined,
    );
    this.#last = Promise.all([this.#last, done]).then(() => undefined);
    return made.catch((error: unknown) => {
      throw caught(error);
    });
  }

  readonly #done = (): undefined => {
    this.#queued -= 1;
    return undefined;
  };
}
