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

/**
 * An array this patch splices, built left to right: the items of `source` before `next` are
 * placed, and the rest follow what is built, unchanged.
 */
interface Cursor {
  readonly source: readonly unknown[];
  next: number;
}

/** A watch answer as the edits from the value a subscriber last received ({@link Shared}). */
export class Patch {
  private readonly cursors = new Map<unknown[], Cursor>();

  private constructor(
    private readonly fresh: WeakSet<object>,
    private readonly removed: ((old: unknown) => void) | undefined,
  ) {}

  /**
   * `value` with `patch` applied, sharing every container no edit reaches. The core addresses the
   * splices of one array left to right, each in the positions the ones before it leave, so the
   * array is built once across all of them. `owned` holds the containers of `value` it may write
   * in place, and gains every one it makes; by default it writes none.
   */
  static apply(
    value: unknown,
    patch: WatchPatch,
    removed?: (old: unknown) => void,
    owned = new WeakSet<object>(),
  ): unknown {
    const landing = new Patch(owned, removed);
    let root = value;
    for (const edit of patch.edits) root = landing.edit(root, edit, 0);
    for (const [built, cursor] of landing.cursors) landing.reach(built, cursor, Infinity);
    return root;
  }

  private edit(node: unknown, edit: WatchEdit, depth: number): unknown {
    if (depth === edit.path.length) {
      if (!("insert" in edit)) throw Patch.broken();
      if (typeof node === "string" && typeof edit.insert === "string")
        return node.slice(0, edit.at) + edit.insert + node.slice(edit.at + edit.cut);
      if (!Array.isArray(node) || !Array.isArray(edit.insert)) throw Patch.broken();
      return this.splice(node, edit.at, edit.cut, edit.insert);
    }
    const key = edit.path[depth];
    const copy = this.writable(node, key);
    if (key === undefined || copy === undefined) throw Patch.broken();
    if (depth === edit.path.length - 1 && !("insert" in edit)) {
      this.gone(Reflect.get(copy, key));
      if ("remove" in edit) Reflect.deleteProperty(copy, key);
      else if (Array.isArray(copy) || typeof key === "number" || Object.hasOwn(copy, key))
        Reflect.set(copy, key, edit.value);
      else return this.placed(copy, key, edit.value);
      return copy;
    }
    Reflect.set(copy, key, this.edit(Reflect.get(copy, key), edit, depth + 1));
    return copy;
  }

  /** `node` with `[at, at + cut)` replaced by `insert`, built on from where the last splice left it. */
  private splice(node: unknown[], at: number, cut: number, insert: unknown[]): unknown[] {
    let built = node;
    let cursor = this.cursors.get(node);
    if (cursor === undefined) {
      built = [];
      cursor = { source: node, next: 0 };
      this.cursors.set(built, cursor);
      this.fresh.add(built);
    }
    let tail: unknown[] = [];
    let gone: unknown[] = [];
    if (at < built.length) {
      tail = built.splice(at);
      gone = tail.splice(0, cut);
    } else this.reach(built, cursor, at - 1);
    const end = Math.min(cursor.next + cut - gone.length, cursor.source.length);
    for (let from = cursor.next; from < end; from++) gone.push(cursor.source[from]);
    cursor.next = end;
    this.gone(gone);
    for (const item of insert) built.push(item);
    for (const item of tail) built.push(item);
    return built;
  }

  /** Places the items of `built`'s source until it holds `index`, or the source is spent. */
  private reach(built: unknown[], cursor: Cursor, index: number): void {
    const { source } = cursor;
    while (built.length <= index && cursor.next < source.length) built.push(source[cursor.next++]);
  }

  /** The container as this patch may write it at `key`: itself once made here, else a copy. */
  private writable(node: unknown, key: string | number | undefined): object | undefined {
    const cursor = Array.isArray(node) ? this.cursors.get(node) : undefined;
    if (cursor === undefined || !Array.isArray(node)) return this.copy(node);
    const index = typeof key === "number" ? key : Patch.index(key ?? "");
    this.reach(node, cursor, index ?? Infinity);
    return node;
  }

  /** Hands `removed` what an edit took out, with every array of it this patch splices built. */
  private gone(old: unknown): void {
    if (this.removed === undefined) return;
    if (this.cursors.size > 0) this.built(old);
    this.removed(old);
  }

  private built(value: unknown): void {
    if (Array.isArray(value)) {
      const cursor = this.cursors.get(value);
      if (cursor !== undefined) this.reach(value, cursor, Infinity);
      for (const item of value) this.built(item);
      return;
    }
    const fields = Value.plain(value);
    if (fields !== undefined) for (const field of Object.values(fields)) this.built(field);
  }

  /** `fields` with the new field `key` placed among them ({@link Ordered}). */
  private placed(fields: object, key: string, value: unknown): object {
    const held = Object.entries(fields);
    const at = held.findIndex(
      ([name]) => Patch.index(name) === undefined && Value.compare(key, name) < 0,
    );
    held.splice(at === -1 ? held.length : at, 0, [key, value]);
    const placed = Object.fromEntries(held);
    this.fresh.add(placed);
    return placed;
  }

  /** The array index `name` spells; engines enumerate these first, whatever the insertion order. */
  private static index(name: string): number | undefined {
    const index = /^(?:0|[1-9]\d*)$/.test(name) ? Number(name) : Number.NaN;
    return index < 2 ** 32 - 1 ? index : undefined;
  }

  /** The container as this patch may write it: itself once copied, else a shallow copy. */
  private copy(node: unknown): object | undefined {
    if (Array.isArray(node)) {
      if (this.fresh.has(node)) return node;
      const copy = node.slice();
      this.fresh.add(copy);
      return copy;
    }
    const fields = Value.plain(node);
    if (fields === undefined) return undefined;
    if (this.fresh.has(fields)) return fields;
    const copy = { ...fields };
    this.fresh.add(copy);
    return copy;
  }

  private static broken(): EmbeddedInvariantError {
    return new EmbeddedInvariantError(
      "Embedded watch patch cannot be applied to the cached query result.",
    );
  }
}
