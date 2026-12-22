import { Value } from "../../client/value";
import { record } from "../../lib/record";
import { type Handed, Returned } from "../../lib/returned";
import type { Unreturned } from "../../../../../docs/spec/sync/pages.yaml";
import type { Returned as Wrote } from "../../../../../docs/spec/fields/disclosure.yaml";

/** {@link Unreturned} */
const REVISIONS = /^_component\/embedded\/rev:(get|list|newest|scoped)$/;

/** {@link Unreturned} */
interface Held extends Handed {
  readonly id: string;
  readonly row: object;
  /** {@link Wrote} */
  readonly nested: boolean;
  name: string;
  fields: Record<string, unknown>;
}

/** {@link Unreturned} */
export class Handouts {
  readonly #rows: Held[] = [];
  /** {@link Wrote} */
  readonly #accessors = new WeakMap<object, Map<string, unknown>>();

  get length(): number {
    return this.#rows.length;
  }

  /** {@link Unreturned} */
  hand(answer: unknown, key: "row" | "rows" | "page", depth: number): void {
    const held = record(answer)?.[key];
    for (const row of Array.isArray(held) ? held : [held]) {
      const fields = record(row);
      if (fields === undefined || typeof fields._id !== "string") continue;
      const merged: string[] = [];
      const accessors = new Map<string, unknown>();
      const copied: Record<string, unknown> = {};
      for (const [name, descriptor] of Object.entries(Object.getOwnPropertyDescriptors(fields)))
        if (descriptor.get !== undefined) {
          merged.push(name);
          accessors.set(name, descriptor.get);
        } else if (descriptor.value !== undefined) copied[name] = Value.clone(descriptor.value);
      this.#accessors.set(fields, accessors);
      this.#rows.push({
        id: fields._id,
        row: fields,
        nested: depth > 0,
        name: fields._id,
        fields: copied,
        merged,
      });
    }
  }

  /** {@link Unreturned} */
  revised(name: string, result: unknown, from: number): void {
    if (!REVISIONS.test(name)) return;
    const listed = record(result)?.page;
    const revisions: unknown[] = Array.isArray(listed)
      ? listed
      : Array.isArray(result)
        ? result
        : [result];
    const byRevision = new Map<unknown, Held>();
    for (const held of this.#rows.slice(from))
      if (!byRevision.has(held.fields.revId)) byRevision.set(held.fields.revId, held);
    for (const revision of revisions) {
      const handed = record(revision);
      const revId = handed?.revId;
      if (handed === undefined || typeof revId !== "string") continue;
      const held = byRevision.get(revId);
      if (held === undefined) continue;
      held.name = revId;
      held.fields = Value.clone(handed);
    }
  }

  /** {@link Unreturned} */
  returned(
    result: unknown,
    read: (row: object, root: string) => readonly [unknown] | null,
  ): { readonly value: unknown; readonly ids: string[] } {
    const returned = new Returned();
    const rows = new Map<object, string>(this.#rows.map(({ row, name }) => [row, name]));
    const value = returned.wrote(result, (row) => {
      const name = rows.get(row);
      const accessors = this.#accessors.get(row);
      return name === undefined
        ? undefined
        : {
            name,
            handed: (root: string) => {
              const get = accessors?.get(root);
              return get !== undefined && Reflect.getOwnPropertyDescriptor(row, root)?.get === get;
            },
          };
    });
    const handed = new Map<string, Held>();
    for (const held of this.#rows) {
      let first = handed.get(held.name);
      if (first === undefined) {
        first = { ...held, fields: { ...held.fields } };
        handed.set(held.name, first);
      }
      for (const root of held.merged) {
        if (held.nested) this.#force(held.row, root);
        const original = read(held.row, root);
        if (original === null) continue;
        returned.read(held.name, root);
        if (original[0] !== undefined && !Object.hasOwn(first.fields, root))
          first.fields[root] = original[0];
      }
    }
    const ids = [...returned.returned(value, [...handed.values()])].map(({ id }) => id);
    return { value, ids };
  }

  /** {@link Wrote} */
  #force(row: object, root: string): void {
    const get = this.#accessors.get(row)?.get(root);
    if (typeof get === "function") Reflect.apply(get, row, []);
  }
}
