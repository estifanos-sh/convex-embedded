import { Value } from "../client/value";
import { record } from "./record";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Lazy, Returned as Wrote } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Installed } from "../../../../docs/spec/runtime/shim.yaml";

/** {@link Installed} */
const KEYS = Object.keys;
const OWN = Object.hasOwn;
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

/** {@link Unreturned} */
interface Candidate<R> {
  readonly row: R;
  readonly fields: Record<string, unknown>;
  readonly keys: readonly string[];
  added: boolean;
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
  returned<R extends Handed>(result: unknown, rows: readonly R[]): R[] {
    const documents: Record<string, Candidate<R>> = CREATE(null);
    const revisions: Record<string, Candidate<R>> = CREATE(null);
    for (let at = 0; at < rows.length; at += 1) {
      const row = rows[at];
      if (row?.fields === undefined || !this.#merged(row)) continue;
      const named = OWN(row.fields, "_id") ? documents : revisions;
      named[row.name] = { row, fields: row.fields, keys: KEYS(row.fields), added: false };
    }
    const returned: R[] = [];
    const match = (
      held: Record<string, unknown>,
      named: Record<string, Candidate<R>>,
      name: unknown,
    ): void => {
      const candidate = typeof name === "string" ? named[name] : undefined;
      if (candidate !== undefined && !candidate.added && Returned.#whole(held, candidate)) {
        candidate.added = true;
        returned[returned.length] = candidate.row;
      }
    };
    Returned.#objects(result, (held) => {
      match(held, documents, Returned.#own(held, "_id"));
      match(held, revisions, Returned.#own(held, "revId"));
    });
    return returned;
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

  static #own(this: void, held: Record<string, unknown>, key: string): unknown {
    return OWN(held, key) ? held[key] : undefined;
  }

  static #whole(
    held: Record<string, unknown>,
    { fields, keys }: { fields: Record<string, unknown>; keys: readonly string[] },
  ): boolean {
    for (let at = 0; at < keys.length; at += 1) {
      const key = keys[at];
      if (key !== undefined && (!OWN(held, key) || !Value.equal(held[key], fields[key])))
        return false;
    }
    return true;
  }
}
