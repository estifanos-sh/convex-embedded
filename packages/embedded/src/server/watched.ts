import type { GenericDocument } from "convex/server";

import { PLAIN } from "./clones";

import type { Projected, Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";

/**
 * {@link SupersededLaw}, {@link Projected}: what a run read of its room rows until its answer is
 * sealed: each top field, `table\0rowId\0field`, read by a `get`, an `in`, an `Object.hasOwn` or a
 * descriptor read, whether the row holds it or not, for a write that sets it moves what such a
 * read saw; the empty field for a row whose keys the run listed (`Object.keys`, a spread), which a
 * write to any field moves; and each row it accessed in any way.
 */
export class Watched {
  readonly fields = new Set<string>();
  readonly #accessed = new Set<string>();
  #sealed = false;

  /** {@link Projected}: whether the run accessed room row `rowId` of `table`. */
  accessed(table: string, rowId: string): boolean {
    return this.#accessed.has(`${table}\u0000${rowId}`);
  }

  /** The answer is sealed: what reads a row from now on is its encoding, not the handler. */
  seal(): void {
    this.#sealed = true;
  }

  /** A read of `top` of the row: a system field's counts the row accessed and reads no cell. */
  field(table: string, rowId: string, top: string): void {
    if (this.#sealed) return;
    const key = `${table}\u0000${rowId}`;
    this.#accessed.add(key);
    if (!top.startsWith("_")) this.fields.add(`${key}\u0000${top}`);
  }

  /** Room row `rowId` of `table` as its handler is handed it, every read of it counted, a clone
   * (`Clones`) reading all of it. A write in place is the handler's own and reads nothing. */
  row(table: string, rowId: string, row: GenericDocument): GenericDocument {
    const read = (key: string | symbol) => {
      // A promise resolved with the row reads its `then`, which reads no field.
      if (typeof key === "string" && key !== "then") this.field(table, rowId, key);
    };
    return new Proxy(row, {
      get: (target, key, receiver): unknown => {
        if (key === PLAIN) {
          this.field(table, rowId, "");
          return target;
        }
        read(key);
        return Reflect.get(target, key, receiver);
      },
      has: (target, key) => {
        read(key);
        return Reflect.has(target, key);
      },
      getOwnPropertyDescriptor: (target, key) => {
        read(key);
        return Reflect.getOwnPropertyDescriptor(target, key);
      },
      ownKeys: (target) => {
        this.field(table, rowId, "");
        return Reflect.ownKeys(target);
      },
      set: (target, key, value) => Reflect.set(target, key, value),
    });
  }
}
