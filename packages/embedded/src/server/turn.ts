import { caught, hostedError } from "../lib/error";
import { pinned } from "../runtime/context/scheduler";
import { argsOf, argued, copied, paged } from "../runtime/context/values";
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
  "getUrl",
  "getMetadata",
  "insert",
  "patch",
  "replace",
  "delete",
]);

/** {@link Serial} */
const WRITES: ReadonlySet<PropertyKey> = new Set(["insert", "patch", "replace", "delete"]);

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
          let taken: unknown[];
          try {
            if (key === "paginate") taken = args.map(paged);
            else taken = tracked.has(key) || this.#queued > 0 ? Turn.#taken(key, args) : args;
          } catch (error) {
            return Promise.reject(caught(error));
          }
          const made = async () => await Reflect.apply(held, target, taken);
          if (tracked.has(key)) return this.queue(made);
          if (CALLS.has(key)) return this.act(made, WRITES.has(key));
          const next: unknown = Reflect.apply(held, target, taken);
          return typeof next === "object" && next !== null ? this.through(next) : next;
        };
      },
    });
  }

  /** {@link Serial} */
  static #taken(this: void, key: PropertyKey, args: readonly unknown[]): unknown[] {
    const taken = [...args];
    if (key === "runAfter" || key === "runAt") {
      const [time, reference, given] = args;
      const when = key === "runAt" && time instanceof Date ? time.valueOf() : time;
      taken[0] = when;
      const accepted =
        typeof when === "number" && (key === "runAt" || (Number.isFinite(when) && when >= 0));
      if (accepted) {
        if (key === "runAfter") argsOf(given);
        taken[1] = pinned(reference);
        taken[2] = argued(given);
      }
    }
    const at = args.length - 1;
    if (WRITES.has(key) && at > 0 && args[at] !== undefined)
      taken[at] = copied(args[at], key === "patch" ? "kept" : "dropped", "hosted");
    return taken;
  }

  /** {@link Serial}, {@link Convex} */
  act<T>(work: () => Promise<T>, write = false): Promise<T> {
    if (this.#settled || this.#queued > 0) return this.queue(work);
    if (write) this.#queued += 1;
    const made = work();
    const ended = write ? this.#done : () => undefined;
    const done = made.then(ended, ended);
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
