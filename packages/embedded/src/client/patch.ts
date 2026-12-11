import { EmbeddedInvariantError } from "../lib/error";
import { Value } from "./value";
import type { Ordered, Shared } from "../../../../docs/spec/queries/watches.yaml";
import type { Patched } from "../../../../docs/spec/runtime/client.yaml";
import type { Edits } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Edits} */
export type WatchEdit =
  | { path: Array<string | number>; value: unknown }
  | { path: Array<string | number>; remove: true }
  | { at: number; cut: number; insert: string | unknown[]; path: Array<string | number> };

/** {@link Patched} */
export interface WatchPatch {
  edits: WatchEdit[];
}

/** {@link Patched} */
interface Cursor {
  readonly source: readonly unknown[];
  next: number;
}

/** {@link Patched} {@link Shared} */
export class Patch {
  private readonly cursors = new Map<unknown[], Cursor>();
  /** {@link Ordered} */
  private readonly added = new Map<object, string[]>();

  private constructor(private readonly fresh: WeakSet<object>) {}

  /** {@link Patched} */
  static apply(value: unknown, patch: WatchPatch, owned = new WeakSet<object>()): unknown {
    const landing = new Patch(owned);
    let root = value;
    for (const edit of patch.edits) root = landing.edit(root, edit, 0);
    for (const [built, cursor] of landing.cursors) landing.reach(built, cursor, Infinity);
    for (const [fields, keys] of landing.added) Patch.ordered(fields, keys);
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
      if ("remove" in edit) Reflect.deleteProperty(copy, key);
      else {
        if (!Array.isArray(copy) && typeof key === "string" && !Object.hasOwn(copy, key)) {
          const keys = this.added.get(copy);
          if (keys === undefined) this.added.set(copy, [key]);
          else keys.push(key);
        }
        Reflect.set(copy, key, edit.value);
      }
      return copy;
    }
    Reflect.set(copy, key, this.edit(Reflect.get(copy, key), edit, depth + 1));
    return copy;
  }

  /** {@link Patched} */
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
    let taken = 0;
    if (at < built.length) {
      tail = built.splice(at);
      taken = tail.splice(0, cut).length;
    } else this.reach(built, cursor, at - 1);
    cursor.next = Math.min(cursor.next + cut - taken, cursor.source.length);
    for (const item of insert) built.push(item);
    for (const item of tail) built.push(item);
    return built;
  }

  /** {@link Patched} */
  private reach(built: unknown[], cursor: Cursor, index: number): void {
    const { source } = cursor;
    while (built.length <= index && cursor.next < source.length) built.push(source[cursor.next++]);
  }

  /** {@link Patched} */
  private writable(node: unknown, key: string | number | undefined): object | undefined {
    const cursor = Array.isArray(node) ? this.cursors.get(node) : undefined;
    if (cursor === undefined || !Array.isArray(node)) return this.copy(node);
    const index = typeof key === "number" ? key : Patch.index(key ?? "");
    this.reach(node, cursor, index ?? Infinity);
    return node;
  }

  /** {@link Patched} {@link Ordered} */
  private static ordered(fields: object, added: readonly string[]): void {
    const came = [...new Set(added)]
      .filter((key) => Object.hasOwn(fields, key) && Patch.index(key) === undefined)
      .sort((left, right) => Value.compare(left, right));
    const first = came[0];
    if (first === undefined) return;
    const placed = new Set(came);
    const held = Object.keys(fields).filter(
      (name) => Patch.index(name) === undefined && !placed.has(name),
    );
    let at = held.findIndex((name) => Value.compare(first, name) < 0);
    if (at === -1) at = held.length;
    const order: string[] = [];
    for (const key of came) {
      while (at < held.length && Value.compare(key, held[at]) >= 0) order.push(held[at++]);
      order.push(key);
    }
    order.push(...held.slice(at));
    for (const name of order) {
      const value: unknown = Reflect.get(fields, name);
      Reflect.deleteProperty(fields, name);
      Reflect.set(fields, name, value);
    }
  }

  /** {@link Patched} */
  private static index(name: string): number | undefined {
    const index = /^(?:0|[1-9]\d*)$/.test(name) ? Number(name) : Number.NaN;
    return index < 2 ** 32 - 1 ? index : undefined;
  }

  /** {@link Patched} */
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
