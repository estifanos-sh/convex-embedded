import type { GenericDocument } from "convex/server";

import { Cells } from "../lib/cells";
import { PLAIN } from "./clones";

import type { Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";

/** {@link SupersededLaw} */
export class Watched {
  readonly fields = new Cells();
  #sealed = false;

  seal(): void {
    this.#sealed = true;
  }

  field(table: string, rowId: string, top: string): void {
    if (!this.#sealed && !top.startsWith("_")) this.fields.add(table, rowId, top);
  }

  /** {@link SupersededLaw} */
  row(table: string, rowId: string, row: GenericDocument): GenericDocument {
    const read = (key: string | symbol) => {
      if (typeof key === "string" && key !== "then") this.field(table, rowId, key);
    };
    const watched: GenericDocument = new Proxy(row, {
      get: (target, key, receiver): unknown => {
        if (key === PLAIN) {
          this.field(table, rowId, "");
          return Reflect.get(target, PLAIN) ?? target;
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
