import { EmbeddedInvariantError } from "../lib/error";
import { Value } from "./value";

type Path = Array<string | number>;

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
 * crosses to a tab is what changed, not the whole answer, and no edit at all says it did not
 * change. One rule decides every edit: objects are compared key by key; strings by their common
 * prefix and suffix; arrays by the same window, whose items are compared pairwise when both sides
 * have as many and otherwise matched by `_id`, so only the rows that came, went or changed are
 * sent; and any other value is replaced when it differs. Applying a patch copies only the
 * containers on an edited path, so every unchanged row keeps its identity.
 */
export class Patch {
  /** The edits from `previous` to `next`: none when they are equal, one at the root to replace it. */
  static edits(previous: unknown, next: unknown): WatchEdit[] {
    const edits: WatchEdit[] = [];
    Patch.diff(previous, next, [], edits);
    return edits;
  }

  /**
   * The patch `edits` (from `previous` to `next`) make, or `undefined` when `next` replaces it
   * whole: always for a first answer, which has nothing to patch, since its subscriber may hold
   * an answer an earlier leader gave.
   */
  static between(previous: unknown, next: unknown, edits?: WatchEdit[]): WatchPatch | undefined {
    if (previous === undefined) return undefined;
    const all = edits ?? Patch.edits(previous, next);
    const [first] = all;
    return first !== undefined && first.path.length === 0 && "value" in first
      ? undefined
      : { edits: all };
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
    if (previous === next && typeof previous === "object") return;
    if (Array.isArray(previous) && Array.isArray(next)) {
      const [at, cut] = Patch.window(previous.length, next.length, (left, right) =>
        Value.equal(previous[left], next[right]),
      );
      Patch.rows(previous, next, at, cut, next.length - previous.length + cut, path, edits);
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
      for (const key in after) {
        if (!Object.hasOwn(after, key)) continue;
        path.push(key);
        if (Object.hasOwn(before, key)) Patch.diff(before[key], after[key], path, edits);
        else edits.push({ path: [...path], value: after[key] });
        path.pop();
      }
      for (const key in before) {
        if (Object.hasOwn(before, key) && !Object.hasOwn(after, key))
          edits.push({ path: [...path, key], remove: true });
      }
      return;
    }
    if (!Value.equal(previous, next)) edits.push({ path: [...path], value: next });
  }

  /**
   * Appends the edits for the array window `[at, at + cut)` of `previous` that became
   * `[at, at + put)` of `next`. Each edit is addressed in `next`'s positions, since the edits
   * before it have made everything left of it equal to `next`.
   */
  private static rows(
    previous: unknown[],
    next: unknown[],
    at: number,
    cut: number,
    put: number,
    path: Path,
    edits: WatchEdit[],
  ): void {
    if (cut === put) {
      for (let row = at; row < at + cut; row++) {
        path.push(row);
        Patch.diff(previous[row], next[row], path, edits);
        path.pop();
      }
      return;
    }
    const before = new Set<string>();
    const after = new Set<string>();
    for (let row = at; row < at + cut; row++) Patch.collect(previous[row], before);
    for (let row = at; row < at + put; row++) Patch.collect(next[row], after);
    const absent = (ids: Set<string>, item: unknown): boolean => {
      const id = Patch.id(item);
      return id === undefined || !ids.has(id);
    };
    let left = at;
    let right = at;
    while (left < at + cut || right < at + put) {
      const id = left < at + cut ? Patch.id(previous[left]) : undefined;
      if (id !== undefined && right < at + put && id === Patch.id(next[right])) {
        path.push(right);
        Patch.diff(previous[left], next[right], path, edits);
        path.pop();
        left += 1;
        right += 1;
        continue;
      }
      const from = right;
      const gone = left;
      while (left < at + cut && absent(after, previous[left])) left += 1;
      while (right < at + put && absent(before, next[right])) right += 1;
      if (left === gone && right === from) {
        edits.push({
          at: from,
          cut: at + cut - left,
          insert: next.slice(from, at + put),
          path: [...path],
        });
        return;
      }
      edits.push({ at: from, cut: left - gone, insert: next.slice(from, right), path: [...path] });
    }
  }

  private static id(item: unknown): string | undefined {
    const id = Value.plain(item)?._id;
    return typeof id === "string" ? id : undefined;
  }

  private static collect(item: unknown, ids: Set<string>): void {
    const id = Patch.id(item);
    if (id !== undefined) ids.add(id);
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
