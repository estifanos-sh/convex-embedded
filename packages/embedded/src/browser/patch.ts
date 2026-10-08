import { EmbeddedInvariantError } from "../lib/error";
import { Value } from "../runtime/value";
import type { WatchEdit, WatchPatch } from "./protocol";

type Path = Array<string | number>;

/**
 * A watch answer as the edits that turn the value a subscriber last received into it, so what
 * crosses to a tab is what changed, not the whole answer. One rule decides every edit: objects
 * are compared key by key, arrays of one length index by index, an array whose length moved and
 * a string by their common prefix and suffix, and any other value is replaced when it differs.
 * Applying a patch copies only the containers on an edited path, so every unchanged row keeps
 * its identity.
 */
export class Patch {
  /**
   * The patch from `previous` to `next`, or `undefined` when `next` replaces it whole: always
   * for a first answer, which has nothing to patch, since its subscriber may hold an answer an
   * earlier leader gave.
   */
  static between(previous: unknown, next: unknown): WatchPatch | undefined {
    if (previous === undefined) return undefined;
    const edits: WatchEdit[] = [];
    Patch.diff(previous, next, [], edits);
    const [first] = edits;
    return first !== undefined && first.path.length === 0 && "value" in first
      ? undefined
      : { edits };
  }

  /** `value` with `patch` applied, sharing every container no edit reaches. */
  static apply(value: unknown, patch: WatchPatch): unknown {
    const fresh = new WeakSet<object>();
    let root = value;
    for (const edit of patch.edits) root = Patch.edit(root, edit, 0, fresh);
    return root;
  }

  /** Appends the edits from `previous` to `next`. */
  private static diff(previous: unknown, next: unknown, path: Path, edits: WatchEdit[]): void {
    if (Array.isArray(previous) && Array.isArray(next)) {
      if (previous.length === next.length) {
        for (let index = 0; index < next.length; index += 1) {
          path.push(index);
          Patch.diff(previous[index], next[index], path, edits);
          path.pop();
        }
        return;
      }
      const [at, cut] = Patch.window(previous.length, next.length, (left, right) =>
        Value.equal(previous[left], next[right]),
      );
      edits.push({
        at,
        cut,
        insert: next.slice(at, next.length - previous.length + at + cut),
        path: [...path],
      });
      return;
    }
    if (typeof previous === "string" && typeof next === "string") {
      if (previous === next) return;
      const [at, cut] = Patch.window(
        previous.length,
        next.length,
        (left, right) => previous.charCodeAt(left) === next.charCodeAt(right),
      );
      edits.push({
        at,
        cut,
        insert: next.slice(at, next.length - previous.length + at + cut),
        path: [...path],
      });
      return;
    }
    const before = Value.plain(previous);
    const after = Value.plain(next);
    if (before !== undefined && after !== undefined) {
      for (const key of Object.keys(after)) {
        path.push(key);
        if (Object.hasOwn(before, key)) Patch.diff(before[key], after[key], path, edits);
        else edits.push({ path: [...path], value: after[key] });
        path.pop();
      }
      for (const key of Object.keys(before)) {
        if (!Object.hasOwn(after, key)) edits.push({ path: [...path, key], remove: true });
      }
      return;
    }
    if (!Value.equal(previous, next)) edits.push({ path: [...path], value: next });
  }

  /**
   * The window `[at, at + cut)` of a sequence of `before` items that differs from one of `after`:
   * past their common prefix and before their common suffix.
   */
  private static window(
    before: number,
    after: number,
    same: (left: number, right: number) => boolean,
  ): [number, number] {
    let at = 0;
    while (at < before && at < after && same(at, at)) at += 1;
    let tail = 0;
    while (tail < before - at && tail < after - at && same(before - 1 - tail, after - 1 - tail))
      tail += 1;
    return [at, before - at - tail];
  }

  private static edit(
    node: unknown,
    edit: WatchEdit,
    depth: number,
    fresh: WeakSet<object>,
  ): unknown {
    if (depth === edit.path.length) {
      if (!("insert" in edit)) throw Patch.broken();
      if (typeof node === "string" && typeof edit.insert === "string")
        return node.slice(0, edit.at) + edit.insert + node.slice(edit.at + edit.cut);
      if (!Array.isArray(node) || !Array.isArray(edit.insert)) throw Patch.broken();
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
      if ("remove" in edit) Reflect.deleteProperty(copy, key);
      else Reflect.set(copy, key, edit.value);
      return copy;
    }
    Reflect.set(copy, key, Patch.edit(Reflect.get(copy, key), edit, depth + 1, fresh));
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
