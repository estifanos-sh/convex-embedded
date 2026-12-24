import { Value } from "../client/value";
import { Matched } from "./matched";
import { record } from "./record";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Lazy, Returned as Wrote } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Installed } from "../../../../docs/spec/runtime/shim.yaml";

/** {@link Installed} */
const KEYS = Object.keys;
const LISTED = Array.isArray;
const PROTOTYPE = Object.getPrototypeOf;
const OBJECT = Object.prototype;
const CREATE = Object.create;

/** {@link Unreturned} */
export interface Handed {
  readonly name: string;
  readonly fields: Record<string, unknown> | undefined;
  readonly merged: readonly string[];
}

/** {@link Wrote} */
export interface Original {
  readonly name: string;
  handed(key: string): boolean;
  shown(key: string): { readonly value: unknown } | undefined;
}

/** {@link Unreturned} */
interface Named<F> {
  readonly read: Record<string, true>;
  first: F | undefined;
}

/** {@link Unreturned} {@link Installed} */
export class Returned<F = never> {
  readonly #named: Record<string, Named<F>> = CREATE(null);

  read(name: string, root: string): void {
    this.#entry(name).read[root] = true;
  }

  has(name: string, root: string): boolean {
    return this.#named[name]?.read[root] === true;
  }

  /** {@link Unreturned} */
  first(name: string, row: F): F {
    const named = this.#entry(name);
    if (named.first === undefined) named.first = row;
    return named.first;
  }

  #entry(name: string): Named<F> {
    const known = this.#named[name];
    if (known !== undefined) return known;
    const named: Named<F> = { read: CREATE(null), first: undefined };
    this.#named[name] = named;
    return named;
  }

  /** {@link Wrote} */
  wrote(result: unknown, handed: (row: object) => Original | undefined): unknown {
    if (typeof result !== "object") return result;
    if (result instanceof ArrayBuffer) return new Uint8Array(result).slice().buffer;
    if (Array.isArray(result)) {
      const items: readonly unknown[] = result;
      return items.map((item) => this.wrote(item, handed));
    }
    if (!Returned.#plain(result)) return result;
    const fields: { readonly key: string; readonly value: unknown }[] = [];
    const original = handed(result);
    let ordered = true;
    for (const key of Reflect.ownKeys(result)) {
      if (typeof key !== "string") continue;
      let value: unknown;
      if (original === undefined) {
        if (!Object.prototype.propertyIsEnumerable.call(result, key)) continue;
        value = Reflect.get(result, key);
      } else {
        const shown = original.shown(key);
        if (shown === undefined) continue;
        if (original.handed(key)) this.read(original.name, key);
        value = shown.value;
      }
      const last = fields.at(-1);
      if (last !== undefined && last.key > key) ordered = false;
      fields.push({ key, value });
    }
    if (!ordered) fields.sort((a, b) => (a.key < b.key ? -1 : 1));
    const copied: Record<string, unknown> = {};
    for (const { key, value } of fields)
      if (value !== undefined) Value.put(copied, key, this.wrote(value, handed));
    return copied;
  }

  /** {@link Unreturned} {@link Lazy} */
  returned<R extends Handed>(result: unknown, rows: readonly R[]): readonly R[] {
    const matched = this.matched(rows);
    Returned.#objects(result, (held) => matched.visit(held));
    return matched.rows;
  }

  /** {@link Unreturned} {@link Lazy} */
  matched<R extends Handed>(rows: readonly R[]): Matched<R> {
    const whole: R[] = [];
    for (let at = 0; at < rows.length; at += 1) {
      const row = rows[at];
      if (row !== undefined && this.#merged(row)) whole[whole.length] = row;
    }
    return new Matched(whole);
  }

  #merged(row: Handed): boolean {
    for (let at = 0; at < row.merged.length; at += 1) {
      const root = row.merged[at];
      if (root !== undefined && !this.has(row.name, root)) return false;
    }
    return true;
  }

  static #objects(value: unknown, visit: (held: Record<string, unknown>) => void): void {
    if (typeof value !== "object") return;
    if (LISTED(value)) {
      const items: readonly unknown[] = value;
      for (let at = 0; at < items.length; at += 1) Returned.#objects(items[at], visit);
      return;
    }
    const fields = record(value);
    if (fields === undefined || !Returned.#plain(value)) return;
    visit(fields);
    const keys = KEYS(fields);
    for (let at = 0; at < keys.length; at += 1) {
      const key = keys[at];
      if (key !== undefined) Returned.#objects(fields[key], visit);
    }
  }

  static #plain(this: void, value: unknown): value is object {
    if (typeof value !== "object" || value === null) return false;
    const prototype: unknown = PROTOTYPE(value);
    if (prototype === null || prototype === OBJECT) return true;
    const constructor: unknown = record(prototype)?.constructor;
    return typeof constructor === "function" && constructor.name === "Object";
  }
}
