import { caught } from "../lib/error";
import { paged } from "../runtime/context/values";
import type { Looked, Pointed, Tally } from "./tally";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";
import type { Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Convex } from "../../../../docs/spec/errors/names.yaml";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

/** {@link Serial} */
const READS: ReadonlySet<PropertyKey> = new Set([
  "get",
  "collect",
  "take",
  "first",
  "unique",
  "paginate",
  "next",
  "return",
]);

/** {@link Serial} */
export class Turn {
  #last: Promise<unknown> = Promise.resolve();
  #queued = 0;

  constructor(
    private readonly owed: {
      readonly owes: boolean;
      flush(): Promise<void>;
    },
    /** {@link Nested} */
    private readonly tally?: Tally,
  ) {}

  queue<T>(begin: () => Promise<T>, flushes = true): Promise<T> {
    this.#queued += 1;
    return new Promise<T>((resolve, reject) => {
      this.#last = this.#last.then(() => {
        const begun = (flushes ? this.owed.flush() : Promise.resolve()).then(begin);
        begun.then(resolve, (error: unknown) => reject(caught(error)));
        return begun.then(this.#settled, this.#settled);
      });
    });
  }

  /** {@link Serial} */
  async settle(): Promise<void> {
    for (let last = this.#last; ; last = this.#last) {
      await last;
      if (last === this.#last) return;
    }
  }

  /** {@link Serial} */
  through<T extends object>(reader: T): T {
    return new Proxy(reader, {
      get: (target, key) => {
        const held: unknown = Reflect.get(target, key, target);
        if (typeof held !== "function") return held;
        return (...args: unknown[]) => {
          if (READS.has(key)) return this.#read(key, held, target, args);
          const next: unknown = Reflect.apply(held, target, args);
          return typeof next === "object" && next !== null ? this.through(next) : next;
        };
      },
    });
  }

  /** {@link Serial} */
  async #read(key: PropertyKey, read: Function, target: object, args: unknown[]): Promise<unknown> {
    const taken = key === "paginate" ? args.map(paged) : args;
    return await this.act(async () => {
      if (key === "get") this.tally?.get(args.at(-1));
      return await Reflect.apply(read, target, taken);
    });
  }

  /** {@link Serial}, {@link Convex} */
  after<T>(work: () => Promise<T>): Promise<T> {
    if (this.#queued > 0 || this.owed.owes || this.tally !== undefined) return this.queue(work);
    return work().catch((error: unknown) => {
      throw caught(error);
    });
  }

  /** {@link Serial}, {@link Nested} */
  act<T>(work: () => Promise<T>): Promise<T> {
    const { tally } = this;
    return this.after(tally === undefined ? work : () => tally.act(work));
  }

  /** {@link Serial}, {@link Nested} */
  effect<T>(work: () => Promise<T>, look: Looked): Promise<T> {
    const { tally } = this;
    return this.after(tally === undefined ? work : () => tally.effect(work, look));
  }

  /** {@link Serial}, {@link Hold}, {@link Nested} */
  write<T>(work: () => Promise<T>, flushes = true, row?: Pointed): Promise<T> {
    const { tally } = this;
    return this.queue(tally === undefined ? work : () => tally.write(work, row), flushes);
  }

  readonly #settled = (): undefined => {
    this.#queued -= 1;
    return undefined;
  };
}
