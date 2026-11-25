/**
 * A tree's value and the ops a whole-tree write authors against a view (arch/writers/wtree.md;
 * {@link Diff}: `tree`).
 *
 * A tree is a list whose id index entries name each node's parent: its key orders it among its
 * siblings alone, so a node's subtree moves with it and keeps its keys. The diff applies the list
 * law to each sibling array of the write: a node under the parent it had keeps its key when it
 * stands in one longest run of its siblings in their view order, and every other node of the
 * array is moved (a changed parent is a move) or put under the array's parent, arrays taken in the
 * write's order so a parent is placed before its children. Nodes the write leaves out are dropped,
 * one drop a retracted subtree, after every placement, so a node the write keeps from a dropped
 * subtree is moved out first. `crates/sequence/src/chunk/tree.rs` is the same.
 */
import type { Value } from "convex/values";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../../lib/error";
import type { Chunk } from "./codec";
import { type Ids, type Item, ItemId } from "./items";
import { type Author, Key, type Run } from "./key";
import { List } from "./list";
import { type Counter, Mint } from "./mint";
import type { Op } from "./op";
import type { Router } from "./router";
import type { Span } from "./text";
import type { Diff } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";

/** One node of a tree as it renders: its key, its item, its parent (none: a root) and its level
 * (a root's 1). */
export interface Standing {
  readonly key: Span;
  readonly item: Item;
  readonly parent: ItemId | undefined;
  readonly level: number;
}

/** One node of a whole-tree write, in pre-order: the id it was read with (none for a new node),
 * its value without its `_id` and `parent`, and its parent's place in the write (none: a root). */
export interface Written {
  readonly id: ItemId | undefined;
  readonly value: Value;
  readonly parent: number | undefined;
}

const unentered = (): never => {
  throw new EmbeddedInvariantError("sequence: a tree's node with no index entry");
};

const ROOT = "";

const sameId = (a: ItemId | undefined, b: ItemId | undefined): boolean =>
  a === undefined ? b === undefined : b !== undefined && a.name === b.name;

/** What a diff's placements read and mint: the view, the write, each written node's view node and
 * id, the writer's counter and the ops so far. */
class Placing {
  readonly ops: Op[] = [];

  constructor(
    readonly view: readonly Standing[],
    readonly written: readonly Written[],
    readonly matched: readonly (number | undefined)[],
    readonly ids: (ItemId | undefined)[],
    readonly author: Author,
    readonly counter: Counter,
    readonly router: Router,
  ) {}

  /** The view node a written node matched, and its place in the view. */
  standing(index: number): [number, Standing] | undefined {
    const at = this.matched[index];
    const node = at === undefined ? undefined : this.view[at];
    return at === undefined || node === undefined ? undefined : [at, node];
  }

  /** One sibling array of the write, under `parent`: its nodes that kept their parent and stand in
   * one longest run of their view order keep their keys; every other one is moved there or put,
   * each stretch between two kept nodes minted between their keys. */
  array(array: readonly number[], parent: ItemId | undefined): void {
    const stays: [number, number][] = [];
    array.forEach((index, rank) => {
      const held = this.standing(index);
      if (held !== undefined && sameId(held[1].parent, parent)) stays.push([rank, held[0]]);
    });
    const kept = array.map(() => false);
    for (const index of List.increasing(stays.map(([, at]) => at))) {
      const rank = stays[index]?.[0];
      if (rank !== undefined) kept[rank] = true;
    }
    const keyAt = (rank: number): Span | undefined => {
      const index = array[rank];
      return index === undefined ? undefined : this.standing(index)?.[1].key;
    };
    let left: Span | undefined;
    let rank = 0;
    while (rank < array.length) {
      if (kept[rank]) {
        left = keyAt(rank);
        rank += 1;
        continue;
      }
      let end = rank;
      while (end < array.length && !kept[end]) end += 1;
      const right = keyAt(end);
      const made = Mint.run(
        left === undefined ? undefined : Key.char(left.run, left.off),
        right === undefined ? undefined : Key.char(right.run, right.off),
        end - rank,
        this.author,
        this.counter,
        this.router,
      );
      this.stretch(array.slice(rank, end), parent, made.run, made.off);
      rank = end;
    }
  }

  /** The nodes of one stretch at the keys minted for it from `off`: each matched node moved, the
   * new ones put in one nest. */
  stretch(stretch: readonly number[], parent: ItemId | undefined, run: Run, off: number): void {
    const spans: Span[] = [];
    const fresh: number[] = [];
    stretch.forEach((index, step) => {
      const key: Span = { run, off: off + step, len: 1 };
      const held = this.standing(index);
      if (held !== undefined) {
        this.ops.push({ kind: "hang", id: held[1].item.id, parent, spans: [key] });
        return;
      }
      const last = spans[spans.length - 1];
      if (last !== undefined && last.off + last.len === key.off)
        spans[spans.length - 1] = { run: last.run, off: last.off, len: last.len + 1 };
      else spans.push(key);
      fresh.push(index);
    });
    if (fresh.length === 0) return;
    const items: Item[] = [];
    for (const index of fresh) {
      const id = new ItemId(this.author, this.counter.next++);
      this.ids[index] = id;
      const each = this.written[index];
      if (each === undefined)
        throw new EmbeddedInvariantError("sequence: a written node past the write");
      items.push({ id, value: each.value });
    }
    this.ops.push({ kind: "nest", parent, spans, items });
  }
}

export class Tree {
  /** A tree's standing nodes in pre-order, siblings in key order, from its chunks in router order
   * and its index chunks. A node an ancestor of which holds no entry is retracted, and renders
   * nowhere. */
  static render(this: void, chunks: readonly Chunk[], ids: readonly Ids[]): Standing[] {
    const parents = new Map<string, ItemId | undefined>();
    for (const each of ids)
      for (const entry of each.entries)
        parents.set(entry.id.name, (entry.node ?? unentered()).parent);
    const keyed = List.keyed(chunks);
    const children = new Map<string, number[]>();
    keyed.forEach(([, item], at) => {
      if (!parents.has(item.id.name)) unentered();
      const name = parents.get(item.id.name)?.name ?? ROOT;
      const kids = children.get(name);
      if (kids === undefined) children.set(name, [at]);
      else kids.push(at);
    });
    const out: Standing[] = [];
    const stack: [number, number][] = [];
    const push = (parent: string, level: number): void => {
      const kids = children.get(parent) ?? [];
      for (let at = kids.length - 1; at >= 0; at--) stack.push([kids[at] ?? 0, level]);
    };
    push(ROOT, 1);
    for (let top = stack.pop(); top !== undefined; top = stack.pop()) {
      const [at, level] = top;
      const entry = keyed[at];
      if (entry === undefined) continue;
      const [key, item] = entry;
      out.push({ key, item, parent: parents.get(item.id.name), level });
      push(item.id.name, level + 1);
    }
    return out;
  }

  /** Each written node's level, a root's 1: refused when a node comes before its parent, and past
   * `levels` as `limitExceeded` ({@link Depth}). */
  static #leveled(written: readonly Written[], levels: number): void {
    const out: number[] = [];
    written.forEach((each, at) => {
      let level = 1;
      if (each.parent !== undefined) {
        if (each.parent >= at)
          throw new EmbeddedInvalidArgumentError("a tree's node written before its parent");
        level = (out[each.parent] ?? 0) + 1;
      }
      if (level > levels)
        throw new EmbeddedInadmissibleError("limitExceeded", {
          message: `a tree written ${level} levels deep, past its ${levels}`,
        });
      out.push(level);
    });
  }

  /** The ops that take the tree of `view` (in `router`'s keys) to `written`, minted under
   * `author`'s `counter`: each sibling array's moves and puts, the write's arrays in order, then
   * drops, then sets. */
  static diff(
    this: void,
    view: readonly Standing[],
    written: readonly Written[],
    author: Author,
    counter: Counter,
    router: Router,
    levels: number,
  ): Op[] {
    Tree.#leveled(written, levels);
    const at = new Map<string, number>();
    view.forEach((node, index) => at.set(node.item.id.name, index));
    const matched: (number | undefined)[] = [];
    for (const each of written) {
      if (each.id === undefined) {
        matched.push(undefined);
        continue;
      }
      const index = at.get(each.id.name);
      if (index === undefined) throw List.unheld(each.id);
      at.delete(each.id.name);
      matched.push(index);
    }
    const arrays: number[][] = Array.from({ length: written.length + 1 }, () => []);
    written.forEach((each, index) =>
      arrays[each.parent === undefined ? 0 : each.parent + 1]?.push(index),
    );
    const ids = matched.map((viewAt) => (viewAt === undefined ? undefined : view[viewAt]?.item.id));
    const placing = new Placing(view, written, matched, ids, author, counter, router);
    arrays.forEach((array, slot) => {
      const parent = slot === 0 ? undefined : placing.ids[slot - 1];
      if (slot > 0 && parent === undefined)
        throw new EmbeddedInvariantError("sequence: a tree's parent placed before its children");
      placing.array(array, parent);
    });
    const ops = placing.ops;
    const held = view.map(() => false);
    for (const viewAt of matched) if (viewAt !== undefined) held[viewAt] = true;
    const kept = new Map<string, boolean>();
    view.forEach((node, index) => kept.set(node.item.id.name, held[index] ?? false));
    view.forEach((node, index) => {
      const parentKept = node.parent === undefined || (kept.get(node.parent.name) ?? false);
      if (!held[index] && parentKept) ops.push({ kind: "drop", id: node.item.id, spans: [] });
    });
    written.forEach((each, index) => {
      const viewAt = matched[index];
      const node = viewAt === undefined ? undefined : view[viewAt];
      if (node !== undefined) List.assigned(node.item, each.value, ops);
    });
    return ops;
  }
}
