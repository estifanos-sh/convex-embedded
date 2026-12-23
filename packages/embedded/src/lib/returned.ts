import { Value } from "../client/value";
import { record } from "./record";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Lazy, Returned as Wrote } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Unreturned} */
export interface Handed {
  readonly name: string;
  readonly fields: Record<string, unknown> | undefined;
  readonly merged: readonly string[];
}

/** {@link Unreturned} */
export class Returned {
  readonly #read = new Map<string, Set<string>>();

  read(name: string, root: string): void {
    const read = this.#read.get(name);
    if (read === undefined) this.#read.set(name, new Set([root]));
    else read.add(root);
  }

  has(name: string, root: string): boolean {
    return this.#read.get(name)?.has(root) === true;
  }

  /** {@link Wrote} */
  wrote(
    result: unknown,
    handed: (row: object) => { readonly name: string; handed(key: string): boolean } | undefined,
  ): unknown {
    if (typeof result !== "object") return result;
    if (result instanceof ArrayBuffer) return new Uint8Array(result).slice().buffer;
    if (Array.isArray(result)) {
      const items: readonly unknown[] = result;
      return items.map((item) => this.wrote(item, handed));
    }
    if (!Returned.#plain(result)) return result;
    const fields = new Map<string, unknown>();
    const original = handed(result);
    for (const key of Reflect.ownKeys(result)) {
      if (typeof key !== "string" || !Object.prototype.propertyIsEnumerable.call(result, key))
        continue;
      if (original?.handed(key) === true) this.read(original.name, key);
      fields.set(key, Reflect.get(result, key));
    }
    const copied: Record<string, unknown> = {};
    for (const key of [...fields.keys()].sort()) {
      const value = fields.get(key);
      if (value !== undefined) Value.put(copied, key, this.wrote(value, handed));
    }
    return copied;
  }

  /** {@link Unreturned} {@link Lazy} */
  returned<R extends Handed>(result: unknown, rows: readonly R[]): Set<R> {
    const named = new Map<string, R>();
    for (const row of rows) named.set(row.name, row);
    const returned = new Set<R>();
    Returned.#objects(result, (held) => {
      const name = Returned.#own(held, "_id") ?? Returned.#own(held, "revId");
      const row = typeof name === "string" ? named.get(name) : undefined;
      if (
        row?.fields !== undefined &&
        row.merged.every((root) => this.has(row.name, root)) &&
        Returned.#whole(held, row.fields)
      )
        returned.add(row);
    });
    return returned;
  }

  static #objects(value: unknown, visit: (held: Record<string, unknown>) => void): void {
    if (typeof value !== "object") return;
    if (Array.isArray(value)) {
      for (const child of value) Returned.#objects(child, visit);
      return;
    }
    const fields = record(value);
    if (fields === undefined || !Returned.#plain(value)) return;
    visit(fields);
    for (const child of Object.values(fields)) Returned.#objects(child, visit);
  }

  static #plain(this: void, value: unknown): value is object {
    if (typeof value !== "object" || value === null) return false;
    const prototype: unknown = Object.getPrototypeOf(value);
    if (prototype === null || prototype === Object.prototype) return true;
    const constructor: unknown = record(prototype)?.constructor;
    return typeof constructor === "function" && constructor.name === "Object";
  }

  static #own(this: void, held: Record<string, unknown>, key: string): unknown {
    return Object.hasOwn(held, key) ? held[key] : undefined;
  }

  static #whole(held: Record<string, unknown>, row: Record<string, unknown>): boolean {
    for (const key of Object.keys(row))
      if (!Object.hasOwn(held, key) || !Value.equal(held[key], row[key])) return false;
    return true;
  }
}
