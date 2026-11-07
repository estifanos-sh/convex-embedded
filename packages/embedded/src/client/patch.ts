import { EmbeddedInvariantError } from "../lib/error";
import { Value } from "./value";
import type { Ordered, Shared } from "../../../../docs/spec/queries/watches.yaml";

/**
 * One edit of a watch answer at `path` (object keys and array indexes from the root): a value set
 * or a key removed there, or the window `[at, at + cut)` of the array or string there replaced by
 * `insert`.
 */
export type WatchEdit =
  | { path: Array<string | number>; value: unknown }
  | { path: Array<string | number>; remove: true }
  | { at: number; cut: number; insert: string | unknown[]; path: Array<string | number> };

/** The edits that turn the answer a subscriber last received into the new one. */
export interface WatchPatch {
  edits: WatchEdit[];
}

/** A watch answer as the edits from the value a subscriber last received ({@link Shared}). */
export class Patch {
  /** `value` with `patch` applied, sharing every container no edit reaches. */
  static apply(value: unknown, patch: WatchPatch, removed?: (old: unknown) => void): unknown {
    const fresh = new WeakSet<object>();
    let root = value;
    for (const edit of patch.edits) root = Patch.edit(root, edit, 0, fresh, removed);
    return root;
  }

  private static edit(
    node: unknown,
    edit: WatchEdit,
    depth: number,
    fresh: WeakSet<object>,
    removed: ((old: unknown) => void) | undefined,
  ): unknown {
    if (depth === edit.path.length) {
      if (!("insert" in edit)) throw Patch.broken();
      if (typeof node === "string" && typeof edit.insert === "string")
        return node.slice(0, edit.at) + edit.insert + node.slice(edit.at + edit.cut);
      if (!Array.isArray(node) || !Array.isArray(edit.insert)) throw Patch.broken();
      removed?.(node.slice(edit.at, edit.at + edit.cut));
      const spliced = [
        ...node.slice(0, edit.at),
        ...edit.insert,
        ...node.slice(edit.at + edit.cut),
      ];
      fresh.add(spliced);
      return spliced;
    }
    const key = edit.path[depth];
    const copy = Patch.copy(node, fresh);
    if (key === undefined || copy === undefined) throw Patch.broken();
    if (depth === edit.path.length - 1 && !("insert" in edit)) {
      removed?.(Reflect.get(copy, key));
      if ("remove" in edit) Reflect.deleteProperty(copy, key);
      else if (Array.isArray(copy) || typeof key === "number" || Object.hasOwn(copy, key))
        Reflect.set(copy, key, edit.value);
      else return Patch.placed(copy, key, edit.value, fresh);
      return copy;
    }
    Reflect.set(copy, key, Patch.edit(Reflect.get(copy, key), edit, depth + 1, fresh, removed));
    return copy;
  }

  /** `fields` with the new field `key` placed among them ({@link Ordered}). */
  private static placed(
    fields: object,
    key: string,
    value: unknown,
    fresh: WeakSet<object>,
  ): object {
    const held = Object.entries(fields);
    const at = held.findIndex(
      ([name]) => Patch.index(name) === undefined && Value.compare(key, name) < 0,
    );
    held.splice(at === -1 ? held.length : at, 0, [key, value]);
    const placed = Object.fromEntries(held);
    fresh.add(placed);
    return placed;
  }

  /** The array index `name` spells; engines enumerate these first, whatever the insertion order. */
  private static index(name: string): number | undefined {
    const index = /^(?:0|[1-9]\d*)$/.test(name) ? Number(name) : Number.NaN;
    return index < 2 ** 32 - 1 ? index : undefined;
  }

  /** The container as this patch may write it: itself once copied, else a shallow copy. */
  private static copy(node: unknown, fresh: WeakSet<object>): object | undefined {
    if (Array.isArray(node)) {
      if (fresh.has(node)) return node;
      const copy = node.slice();
      fresh.add(copy);
      return copy;
    }
    const fields = Value.plain(node);
    if (fields === undefined) return undefined;
    if (fresh.has(fields)) return fields;
    const copy = { ...fields };
    fresh.add(copy);
    return copy;
  }

  private static broken(): EmbeddedInvariantError {
    return new EmbeddedInvariantError(
      "Embedded watch patch cannot be applied to the cached query result.",
    );
  }
}
