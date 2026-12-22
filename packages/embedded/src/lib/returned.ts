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
    handed: (
      row: object,
      key: string,
    ) => { readonly name: string; readonly get: unknown } | undefined,
  ): unknown {
    if (result instanceof ArrayBuffer) return new Uint8Array(result).slice().buffer;
    if (Array.isArray(result)) {
      const items: readonly unknown[] = result;
      return items.map((item) => this.wrote(item, handed));
    }
    if (!Returned.#plain(result)) return result;
    const fields: [string, unknown][] = [];
    for (const key of Reflect.ownKeys(result)) {
      if (typeof key !== "string") continue;
      const descriptor = Reflect.getOwnPropertyDescriptor(result, key);
      if (descriptor?.enumerable !== true) continue;
      if (descriptor.get !== undefined) {
        const original = handed(result, key);
        if (original !== undefined && original.get === descriptor.get)
          this.read(original.name, key);
      }
      fields.push([key, Reflect.get(result, key)]);
    }
    fields.sort(([one], [other]) => (one === other ? 0 : one < other ? -1 : 1));
    const copied: [string, unknown][] = [];
    for (const [key, value] of fields)
      if (value !== undefined) copied.push([key, this.wrote(value, handed)]);
    return Object.fromEntries(copied);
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
    return Object.entries(row).every(
      ([key, child]) => Object.hasOwn(held, key) && Value.equal(held[key], child),
    );
  }
}
