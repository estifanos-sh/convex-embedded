import type { JSONValue } from "convex/values";

import { record } from "../../lib/record";
import { type Handed, Returned } from "../../lib/returned";
import type { NativeShim } from "../chunks";
import { captured } from "./values";
import type { Unreturned } from "../../../../../docs/spec/sync/pages.yaml";
import type { Returned as Wrote } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Installed } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Installed} */
const KEYS = Object.keys;
const DESCRIBED = Reflect.getOwnPropertyDescriptor;
const APPLY = Reflect.apply;
const OWN = Object.hasOwn;
const LISTED = Array.isArray;
const CREATE = Object.create;

/** {@link Unreturned} */
const REVISIONS = [
  "_component/embedded/rev:get",
  "_component/embedded/rev:list",
  "_component/embedded/rev:newest",
  "_component/embedded/rev:scoped",
];

/** {@link Unreturned} */
interface Held extends Handed {
  readonly id: string;
  readonly row: object;
  /** {@link Wrote} */
  readonly nested: boolean;
  /** {@link Wrote} */
  readonly accessors: Record<string, unknown>;
  name: string;
  fields: Record<string, unknown>;
}

/** {@link Unreturned} {@link Installed} */
export class Handouts {
  readonly #rows: Held[] = [];

  constructor(private readonly shim: NativeShim) {}

  get length(): number {
    return this.#rows.length;
  }

  /** {@link Unreturned} */
  hand(answer: unknown, key: "row" | "rows" | "page", depth: number): void {
    const held = record(answer)?.[key];
    const rows: readonly unknown[] = LISTED(held) ? held : [held];
    for (let at = 0; at < rows.length; at += 1) {
      const fields = record(rows[at]);
      if (fields === undefined || typeof fields._id !== "string") continue;
      const merged = this.shim.roots(fields) ?? [];
      const accessors: Record<string, unknown> = CREATE(null);
      for (let root = 0; root < merged.length; root += 1) {
        const name = merged[root];
        if (name !== undefined)
          accessors[name] = depth > 0 ? DESCRIBED(fields, name)?.get : undefined;
      }
      const copied: Record<string, unknown> = {};
      const names = KEYS(fields);
      for (let named = 0; named < names.length; named += 1) {
        const name = names[named];
        if (name === undefined || name in accessors) continue;
        const value = fields[name];
        if (value !== undefined) copied[name] = captured(value);
      }
      this.#rows[this.#rows.length] = {
        id: fields._id,
        row: fields,
        nested: depth > 0,
        accessors,
        name: fields._id,
        fields: copied,
        merged,
      };
    }
  }

  /** {@link Unreturned} */
  revised(name: string, result: unknown, from: number): void {
    if (!Handouts.#revisions(name)) return;
    const listed = record(result)?.page;
    const revisions: readonly unknown[] = LISTED(listed)
      ? listed
      : LISTED(result)
        ? result
        : [result];
    const byRevision: Record<string, Held> = CREATE(null);
    for (let at = from; at < this.#rows.length; at += 1) {
      const held = this.#rows[at];
      const revId = held?.fields.revId;
      if (held !== undefined && typeof revId === "string" && !(revId in byRevision))
        byRevision[revId] = held;
    }
    for (let at = 0; at < revisions.length; at += 1) {
      const handed = record(revisions[at]);
      const revId = handed?.revId;
      if (handed === undefined || typeof revId !== "string") continue;
      const held = byRevision[revId];
      if (held === undefined) continue;
      held.name = revId;
      held.fields = { ...record(captured(handed)) };
    }
  }

  /** {@link Unreturned} {@link Wrote} */
  returned(result: unknown): { readonly value: JSONValue; readonly ids: string[] } {
    const named: Record<string, JSONValue>[] = [];
    const value = captured(result === undefined ? null : result, "plain", (object) => {
      if (OWN(object, "_id") || OWN(object, "revId")) named[named.length] = object;
    });
    const returned = new Returned<Held>();
    const handed: Held[] = [];
    for (let at = 0; at < this.#rows.length; at += 1) {
      const held = this.#rows[at];
      if (held === undefined) continue;
      const first = returned.first(held.name, held);
      if (first === held) handed[handed.length] = first;
      for (let merged = 0; merged < held.merged.length; merged += 1) {
        const root = held.merged[merged];
        if (root === undefined) continue;
        if (held.nested) Handouts.#force(held, root);
        const original = this.shim.read(held.row, root);
        if (original === null) continue;
        returned.read(held.name, root);
        if (original[0] !== undefined && !OWN(first.fields, root))
          first.fields[root] = captured(original[0]);
      }
    }
    const matched = returned.matched(handed);
    for (let at = 0; at < named.length; at += 1) {
      const object = named[at];
      if (object !== undefined) matched.visit(object);
    }
    const rows = matched.rows;
    const ids: string[] = [];
    for (let at = 0; at < rows.length; at += 1) {
      const row = rows[at];
      if (row !== undefined) ids[ids.length] = row.id;
    }
    return { value, ids };
  }

  /** {@link Unreturned} */
  static #revisions(this: void, name: string): boolean {
    for (let at = 0; at < REVISIONS.length; at += 1) if (name === REVISIONS[at]) return true;
    return false;
  }

  /** {@link Wrote} */
  static #force(this: void, held: Held, root: string): void {
    const get = held.accessors[root];
    if (typeof get === "function") APPLY(get, held.row, []);
  }
}
