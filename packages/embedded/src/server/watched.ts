import type { GenericDocument } from "convex/server";
import { v, type Infer } from "convex/values";

import { Cells } from "../lib/cells";
import { PLAIN } from "./clones";

import type { Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";

/** {@link SupersededLaw} */
export const cellValidator = () =>
  v.object({ table: v.string(), id: v.string(), cell: v.string() });
export type Cell = Infer<ReturnType<typeof cellValidator>>;

/** {@link SupersededLaw} */
export class Watched {
  readonly fields = new Cells();
  #sealed = false;
  /** {@link SupersededLaw} */
  #handing: GenericDocument | undefined;

  /** `every` watches unroomed tables too, as an accounted record's claims need. */
  constructor(readonly every = false) {}

  seal(): void {
    this.#sealed = true;
  }

  /** {@link SupersededLaw} */
  add(read: readonly Cell[]): void {
    if (!this.#sealed) for (const { table, id, cell } of read) this.fields.add(table, id, cell);
  }

  /** {@link SupersededLaw} */
  static listed(this: void, cells: Cells): Cell[] {
    return [...cells.entries()].map(([table, id, cell]) => ({ table, id, cell }));
  }

  /** {@link SupersededLaw} */
  hand(row: GenericDocument): void {
    this.#handing = row;
  }

  field(table: string, rowId: string, top: string): void {
    if (!this.#sealed && !top.startsWith("_")) this.fields.add(table, rowId, top);
  }

  /** {@link SupersededLaw} */
  row(table: string, rowId: string, row: GenericDocument): GenericDocument {
    const read = (key: string | symbol) => {
      if (typeof key === "string") this.field(table, rowId, key);
    };
    const watched: GenericDocument = new Proxy(row, {
      get: (target, key, receiver): unknown => {
        if (key === PLAIN) {
          this.field(table, rowId, "");
          return Reflect.get(target, PLAIN) ?? target;
        }
        if (key === "then" && receiver === this.#handing) this.#handing = undefined;
        else read(key);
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
      set: (target, key, value, receiver) =>
        receiver === watched && !Watched.#accessed(target, key)
          ? Reflect.set(target, key, value)
          : Reflect.set(target, key, value, receiver),
    });
    return watched;
  }

  /** {@link SupersededLaw} */
  static #accessed(this: void, row: object, key: string | symbol): boolean {
    for (let at: object | null = row; at !== null; at = Reflect.getPrototypeOf(at)) {
      const held = Reflect.getOwnPropertyDescriptor(at, key);
      if (held !== undefined) return held.get !== undefined || held.set !== undefined;
    }
    return false;
  }
}
