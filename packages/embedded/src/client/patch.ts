import { EmbeddedInvariantError } from "../lib/error";
import { Value } from "./value";
import type { WatchEdit as CoreEdit } from "../storage/call";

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

/**
 * A watch answer as the edits that turn the value a subscriber last received into it, so what
 * crosses to a tab is what changed, not the whole answer. The core decides the edits
 * (`crates/kernel/src/edits.rs`) and names where each one's payload stands in the new answer;
 * the host takes the payloads from the answer it decoded once. Applying a patch copies only the
 * containers on an edited path, so every unchanged row keeps its identity.
 */
export class Patch {
  /** The patch the core's `edits` make, their payloads taken from `next`, the answer they reach. */
  static resolve(edits: readonly CoreEdit[], next: unknown): WatchPatch {
    return {
      edits: edits.map((edit): WatchEdit => {
        switch (edit.kind) {
          case "set":
            return { path: edit.path, value: Patch.at(next, edit.path) };
          case "remove":
            return { path: edit.path, remove: true };
          case "splice": {
            const node = Patch.at(next, edit.path);
            if (typeof node !== "string" && !Array.isArray(node)) throw Patch.broken();
            return {
              at: edit.at,
              cut: edit.cut,
              insert: node.slice(edit.at, edit.at + edit.put),
              path: edit.path,
            };
          }
        }
      }),
    };
  }

  static of(edits: readonly CoreEdit[], payloads: unknown): WatchPatch {
    if (!Array.isArray(payloads)) throw Patch.broken();
    return {
      edits: edits.map((edit, at): WatchEdit => {
        switch (edit.kind) {
          case "set":
            return { path: edit.path, value: payloads[at] };
          case "remove":
            return { path: edit.path, remove: true };
          case "splice": {
            const insert = payloads[at];
            if (typeof insert !== "string" && !Array.isArray(insert)) throw Patch.broken();
            return { at: edit.at, cut: edit.cut, insert, path: edit.path };
          }
        }
      }),
    };
  }

  private static at(root: unknown, path: readonly string[]): unknown {
    let node = root;
    for (const key of path) {
      if (typeof node !== "object" || node === null) throw Patch.broken();
      node = Reflect.get(node, key);
    }
    return node;
  }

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
      else Reflect.set(copy, key, edit.value);
      return copy;
    }
    Reflect.set(copy, key, Patch.edit(Reflect.get(copy, key), edit, depth + 1, fresh, removed));
    return copy;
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
