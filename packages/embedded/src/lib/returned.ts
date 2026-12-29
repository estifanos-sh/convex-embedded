import { Matched } from "./matched";
import { record } from "./record";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Absent, Held } from "../../../../docs/spec/patterns.yaml";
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

/** {@link Unreturned} {@link Installed} */
export class Returned {
  readonly #read: Record<string, Record<string, true>> = CREATE(null);

  read(name: string, root: string): void {
    (this.#read[name] ??= CREATE(null))[root] = true;
  }

  has(name: string, root: string): boolean {
    return this.#read[name]?.[root] === true;
  }

  /** {@link Unreturned} {@link Held} {@link Absent} */
  returned<R extends Handed>(result: unknown, rows: readonly R[]): readonly R[] {
    const matched = this.matched(rows);
    Returned.#objects(result, (held) => matched.visit(held));
    return matched.rows;
  }

  /** {@link Unreturned} {@link Held} {@link Absent} */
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
