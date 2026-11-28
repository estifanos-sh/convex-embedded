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

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Flat, type Placed as Ordered } from "../flat";
import { Values } from "../values";
import { Bits } from "./bits";
import type { Chunk } from "./codec";
import { type Ids, type Item, ItemId, type Placed } from "./items";
import { type Author, Key, type Run } from "./key";
import type { Tie } from "./tie";
import { List } from "./list";
import { type Counter, Mint } from "./mint";
import type { Op } from "./op";
import type { Router } from "./router";
import type { Span } from "./text";
import type { Diff } from "../../../../../docs/spec/fields/kinds.yaml";

/** One node of a tree as it renders: its key, its item and its parent (none: a root). */
export interface Standing {
  readonly key: Span;
  readonly item: Item;
  readonly parent: ItemId | undefined;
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

/** The keys of a written node that place it rather than hold its value. */
const NODE: readonly string[] = ["_id", "parent"];

const NOWHERE = 0xffffffff;

/** The parent a sibling array of the write hangs under: the roots', a held node's, or a new
 * node's. */
type Under = ItemId | "root" | "new";

/** The `_id` a written node names, none for a new one; {@link Tree.diff}'s match refused every
 * other spelling. */
const named = (node: Value): ItemId | undefined => {
  const id = Values.get(node, "_id");
  return typeof id === "string" ? ItemId.decode(id) : undefined;
};

/** The id an object item of a write names by its `_id`, when `held` holds it; none for a new one.
 * `crates/sequence/src/chunk/fold.rs` (`listed`) is the same. */
const listed = (node: Value, held: boolean): ItemId | undefined => {
  const fields = Values.object(node);
  if (fields === undefined)
    throw new EmbeddedInvalidArgumentError("an object list's item is an object");
  const text = fields._id;
  if (text === undefined) return undefined;
  if (typeof text !== "string")
    throw new EmbeddedInvalidArgumentError("an _id is the string a read gave");
  const id = held ? ItemId.decode(text) : undefined;
  if (id === undefined)
    throw new EmbeddedInvalidArgumentError(`an _id the field does not hold: ${text}`);
  return id;
};

/** A new node as the tree holds it: as written, without the keys that place it. */
const stored = (node: Value): Value => {
  const value: Record<string, Value> = {};
  for (const [key, held] of Object.entries(Values.object(node) ?? {}))
    if (held !== undefined && !NODE.includes(key)) value[key] = held;
  return value;
};

/** The first of `lo..hi` at which `low` no longer holds, `low` holding for a prefix of them. */
const partition = (lo: number, hi: number, low: (at: number) => boolean): number => {
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (low(mid)) lo = mid + 1;
    else hi = mid;
  }
  return lo;
};

/** The id index's entries numbered in id order across its chunks. */
class Entries {
  /** The entries before each chunk. */
  readonly #starts: number[] = [];

  constructor(readonly ids: readonly Ids[]) {
    let total = 0;
    for (const each of ids) {
      this.#starts.push(total);
      total += each.entries.length;
    }
    this.#starts.push(total);
  }

  get length(): number {
    return this.#starts[this.#starts.length - 1] ?? 0;
  }

  get(at: number): Placed | undefined {
    const chunk =
      partition(0, this.#starts.length, (index) => (this.#starts[index] ?? 0) <= at) - 1;
    return this.ids[chunk]?.entries[at - (this.#starts[chunk] ?? 0)];
  }

  /** The number of `id`'s entry. */
  find(id: ItemId): number | undefined {
    let [lo, hi] = [0, this.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const entry = this.get(mid);
      if (entry === undefined) return undefined;
      const order = entry.id.order(id);
      if (order === 0) return mid;
      if (order < 0) lo = mid + 1;
      else hi = mid;
    }
    return undefined;
  }
}

/** The view as a diff reads it: the index's entries, and the place in key order of the item each
 * names, which a standing node's key and item are read at. */
class Viewed {
  readonly entries: Entries;
  /** The items before each chunk. */
  readonly #starts: number[] = [];
  /** By entry, the place its item stands at, {@link NOWHERE} where no chunk holds it. */
  readonly #places: Uint32Array;
  readonly #known: Bits;
  readonly #standing: Bits;
  readonly #climb: number[] = [];

  constructor(
    readonly chunks: readonly Chunk[],
    ids: readonly Ids[],
  ) {
    this.entries = new Entries(ids);
    for (const each of ids)
      for (const entry of each.entries) if (entry.node === undefined) unentered();
    let total = 0;
    for (const chunk of chunks) {
      this.#starts.push(total);
      total += chunk.items === undefined ? 0 : Math.min(chunk.text.chars, chunk.items.length);
    }
    this.#starts.push(total);
    this.#places = new Uint32Array(this.entries.length).fill(NOWHERE);
    let place = 0;
    for (const [, item] of List.forward(chunks, 0))
      this.#places[this.entries.find(item.id) ?? unentered()] = place++;
    this.#known = new Bits(this.entries.length);
    this.#standing = new Bits(this.entries.length);
  }

  place(entry: number): number | undefined {
    const place = this.#places[entry];
    return place === undefined || place === NOWHERE ? undefined : place;
  }

  /** The key and item at `place` in key order. */
  at(place: number): [Span, Item] | undefined {
    const chunk =
      partition(0, this.#starts.length, (index) => (this.#starts[index] ?? 0) <= place) - 1;
    const held = this.chunks[chunk];
    if (held === undefined) return undefined;
    for (const each of List.forward([held], place - (this.#starts[chunk] ?? 0))) return each;
    return undefined;
  }

  /** A standing node's key and item, by its id. */
  found(id: ItemId): [Span, Item] | undefined {
    const entry = this.entries.find(id);
    const place = entry === undefined ? undefined : this.place(entry);
    return place === undefined ? undefined : this.at(place);
  }

  /** The parent the entry names, none for a root. */
  parent(entry: number): ItemId | undefined {
    return this.entries.get(entry)?.node?.parent;
  }

  /** Whether the entry's node renders: its item held, and its parent's node rendering, or none.
   * Each entry is climbed once a diff. */
  stands(entry: number): boolean {
    const climb = this.#climb;
    climb.length = 0;
    let at = entry;
    let stands: boolean;
    for (;;) {
      if (this.#known.get(at)) {
        stands = this.#standing.get(at);
        break;
      }
      climb.push(at);
      if (this.place(at) === undefined || climb.length > this.entries.length) {
        stands = false;
        break;
      }
      const parent = this.parent(at);
      if (parent === undefined) {
        stands = true;
        break;
      }
      const next = this.entries.find(parent);
      if (next === undefined) {
        stands = false;
        break;
      }
      at = next;
    }
    for (const each of climb) {
      this.#known.set(each);
      if (stands) this.#standing.set(each);
    }
    return stands;
  }

  /** The place a written node stands at when it stays under the array's parent `under`: a node
   * the view holds whose parent is that one. */
  stays(node: Value, under: Under): number | undefined {
    const id = named(node);
    const entry = id === undefined ? undefined : this.entries.find(id);
    if (entry === undefined || under === "new") return undefined;
    const parent = this.parent(entry);
    const same = under === "root" ? parent === undefined : sameId(parent, under);
    return same ? this.place(entry) : undefined;
  }

  /** A drop of each standing node the write leaves out whose parent it keeps, or a root, in the
   * view's pre-order. */
  drops(marked: Bits, ops: Op[]): void {
    const dropped: [number[], ItemId][] = [];
    for (let entry = 0; entry < this.entries.length; entry++) {
      const placed = this.entries.get(entry);
      if (placed === undefined || marked.get(entry) || this.place(entry) === undefined) continue;
      const parent = this.parent(entry);
      const at = parent === undefined ? undefined : this.entries.find(parent);
      if (parent === undefined || (at !== undefined && marked.get(at)))
        dropped.push([this.path(entry), placed.id]);
    }
    dropped.sort(([a], [b]) => {
      for (let at = 0; at < Math.min(a.length, b.length); at++) {
        const order = (a[at] ?? 0) - (b[at] ?? 0);
        if (order !== 0) return order;
      }
      return a.length - b.length;
    });
    for (const [, id] of dropped) ops.push({ kind: "drop", id, spans: [] });
  }

  /** A standing node's places from its root down to it, which order nodes as the view's
   * pre-order does. */
  path(entry: number): number[] {
    const out: number[] = [];
    for (let at: number | undefined = entry; at !== undefined;) {
      out.push(this.place(at) ?? NOWHERE);
      const parent = this.parent(at);
      at = parent === undefined ? undefined : this.entries.find(parent);
      if (out.length > this.entries.length) break;
    }
    return out.reverse();
  }
}

/** A write's nodes in pre-order: as written, when each node follows its parent's subtree so far as
 * a read gives them, or as {@link Flat.decode} put them, each with its parent's place. */
class Order {
  constructor(
    readonly written: readonly Value[],
    readonly sorted?: readonly Ordered[],
  ) {}

  /** The write as written, when every node's parent is a node its walk holds open. */
  static decode(this: void, written: readonly Value[]): Order | undefined {
    const order = new Order(written);
    const walk = new Walk(order, undefined, undefined);
    while (walk.next() !== undefined) walk.push(undefined);
    return walk.unordered ? undefined : order;
  }

  node(at: number): Value | undefined {
    return this.sorted === undefined ? this.written[at] : this.sorted[at]?.[0];
  }

  /** Whether the node at `at` names node `parent` as its parent, `parent` none for a root;
   * none past the write. */
  names(at: number, parent: number | undefined): boolean | undefined {
    if (this.sorted !== undefined) {
      const sorted = this.sorted[at];
      return sorted === undefined ? undefined : sorted[1] === parent;
    }
    const node = this.written[at];
    if (node === undefined) return undefined;
    const named = Values.get(node, "parent");
    if (named === undefined) return parent === undefined;
    if (parent === undefined) return false;
    if (typeof named === "number")
      return (
        Number.isInteger(named) && named >= 0 && named < this.written.length && named === parent
      );
    if (typeof named === "string") return Values.get(this.written[parent], "_id") === named;
    return false;
  }
}

/** A walk of a write in pre-order from the first node or from a node's first child, holding the
 * nodes it is under open with a frame each: what the walker keeps of each sibling array. */
class Walk<F> {
  #next: number;
  readonly #open: [number, F][] = [];
  /** The parent's place of the node {@link next} answered last. */
  parent: number | undefined;
  /** Whether the walk stopped at a node naming a parent none of the nodes it holds open is: the
   * write is not in pre-order. */
  unordered = false;

  constructor(
    readonly order: Order,
    /** The node whose subtree the walk is, none for the whole write. */
    readonly from: number | undefined,
    readonly root: F,
  ) {
    this.#next = from === undefined ? 0 : from + 1;
  }

  /** The next node's place, the nodes it is not under closed; none past the last node or the
   * first outside the subtree the walk began in. */
  next(): number | undefined {
    const at = this.#next;
    if (this.order.node(at) === undefined) return undefined;
    for (;;) {
      const names = this.order.names(at, this.#top);
      if (names === true) break;
      if (names === undefined || this.#open.pop() === undefined) {
        this.unordered = names === undefined || this.from === undefined;
        return undefined;
      }
    }
    this.#next += 1;
    this.parent = this.#top;
    return at;
  }

  get #top(): number | undefined {
    const open = this.#open[this.#open.length - 1];
    return open === undefined ? this.from : open[0];
  }

  /** The frame of the array the last node stands in. */
  get frame(): F {
    const open = this.#open[this.#open.length - 1];
    return open === undefined ? this.root : open[1];
  }

  /** The last node held open, with the frame of its children's array. */
  push(frame: F): void {
    this.#open.push([this.#next - 1, frame]);
  }
}

/** What a sibling array is under, as {@link Tree.diff} walks it to find the changed ones, and the
 * last place its staying nodes stood at. */
interface Array {
  readonly under: Under;
  last: number | undefined;
  dirty: boolean;
}

/** What a sibling array's staying nodes hold alike with the view from either end: how many
 * stays it holds, how many from the first stand before every later one in order, and how many
 * from the last stand after every earlier one in order. Those keep their keys in every longest
 * run of the array's view order, so only the stays between are collected for it. */
interface Ends {
  readonly stays: number;
  readonly prefix: number;
  readonly suffix: number;
  readonly sorted: boolean;
}

/** What a diff's placements read and mint: the view, the write, the writer's counter, the ops so
 * far and the ids it minted, by their place in the write. */
class Placing {
  readonly ops: Op[] = [];
  readonly #fresh = new Map<number, ItemId>();
  /** Each array's scratch, kept from one array to the next so the arrays allocate once. */
  readonly #stretch: [number, ItemId | undefined][] = [];

  constructor(
    readonly view: Viewed,
    readonly order: Order,
    readonly author: Author,
    readonly tie: Tie,
    readonly counter: Counter,
    readonly router: Router,
  ) {}

  /** The id of the node a slot's array hangs under, none for the roots. */
  under(slot: number): ItemId | undefined {
    if (slot === 0) return undefined;
    const node = this.order.node(slot - 1);
    const id = (node === undefined ? undefined : named(node)) ?? this.#fresh.get(slot - 1);
    if (id === undefined)
      throw new EmbeddedInvariantError("sequence: a tree's parent placed before its children");
    return id;
  }

  /** The array of `slot` as `each` meets it: where each node of it stands when it stays under
   * `parent`. */
  members(
    slot: number,
    parent: ItemId | undefined,
    each: (place: number | undefined) => void,
  ): void {
    const under = parent ?? "root";
    const from = slot === 0 ? undefined : slot - 1;
    const walk = new Walk(this.order, from, undefined);
    for (let at = walk.next(); at !== undefined; at = walk.next()) {
      walk.push(undefined);
      const node = this.order.node(at);
      if (walk.parent === from && node !== undefined) each(this.view.stays(node, under));
    }
  }

  /** The array's stays matched from either end. */
  ends(slot: number, parent: ItemId | undefined): Ends {
    let [stays, lead, sorted] = [0, 0, true];
    let last: number | undefined;
    let after = NOWHERE;
    let before: number | undefined;
    let above: number | undefined;
    this.members(slot, parent, (place) => {
      if (place === undefined) return;
      const rising = last === undefined || last < place;
      if (sorted && rising) lead += 1;
      else {
        sorted = false;
        after = Math.min(after, place);
      }
      if (!rising) {
        before = before === undefined ? last : Math.max(before, last ?? before);
        above = undefined;
      }
      if (above === undefined && (before === undefined || place > before)) above = stays;
      last = place;
      stays += 1;
    });
    const suffix = above === undefined ? 0 : stays - above;
    let prefix = 0;
    if (!sorted) {
      let seen = 0;
      this.members(slot, parent, (place) => {
        if (place === undefined) return;
        if (seen < lead && place < after && seen === prefix) prefix += 1;
        seen += 1;
      });
    }
    return { stays, prefix, suffix, sorted };
  }

  /** One sibling array of the write, under the parent its slot names: its nodes that kept their
   * parent and stand in one longest run of their view order keep their keys; every other one is
   * moved there or put, each stretch between two kept nodes minted between their keys. */
  array(slot: number): void {
    const parent = this.under(slot);
    const ends = this.ends(slot, parent);
    const middle: boolean[] = [];
    if (!ends.sorted) {
      const [from, to] = [ends.prefix, ends.stays - ends.suffix];
      const seq: number[] = [];
      let seen = 0;
      this.members(slot, parent, (place) => {
        if (place === undefined) return;
        if (seen >= from && seen < to) seq.push(place);
        seen += 1;
      });
      for (let at = 0; at < seq.length; at++) middle.push(false);
      for (const index of List.increasing(seq)) middle[index] = true;
    }
    const stretch = this.#stretch;
    stretch.length = 0;
    let left: Span | undefined;
    let seen = 0;
    const under = parent ?? "root";
    const from = slot === 0 ? undefined : slot - 1;
    const walk = new Walk(this.order, from, undefined);
    for (let at = walk.next(); at !== undefined; at = walk.next()) {
      walk.push(undefined);
      const node = this.order.node(at);
      if (walk.parent !== from || node === undefined) continue;
      const place = this.view.stays(node, under);
      let kept = false;
      if (place !== undefined) {
        const rank = seen++;
        kept =
          ends.sorted ||
          rank < ends.prefix ||
          rank >= ends.stays - ends.suffix ||
          (middle[rank - ends.prefix] ?? false);
      }
      if (!kept || place === undefined) {
        stretch.push([at, named(node)]);
        continue;
      }
      const key = this.view.at(place)?.[0];
      this.#flush(parent, left, key);
      left = key;
    }
    this.#flush(parent, left, undefined);
  }

  /** The nodes of the stretch at keys minted between `left` and `right`: each held node moved,
   * the new ones put in one nest. */
  #flush(parent: ItemId | undefined, left: Span | undefined, right: Span | undefined): void {
    const stretch = this.#stretch;
    if (stretch.length === 0) return;
    const made = Mint.run(
      left === undefined ? undefined : Key.char(left.run, left.off),
      right === undefined ? undefined : Key.char(right.run, right.off),
      stretch.length,
      this.author,
      this.tie,
      this.counter,
      this.router,
    );
    const spans: Span[] = [];
    const fresh: number[] = [];
    stretch.forEach(([at, id], step) => {
      const key: Span = { run: made.run, off: made.off + step, len: 1 };
      if (id !== undefined) {
        this.ops.push({ kind: "hang", id, parent, spans: [key] });
        return;
      }
      const last = spans[spans.length - 1];
      if (last !== undefined && last.off + last.len === key.off)
        spans[spans.length - 1] = { run: last.run, off: last.off, len: last.len + 1 };
      else spans.push(key);
      fresh.push(at);
    });
    const items: Item[] = [];
    for (const at of fresh) {
      const id = new ItemId(this.author, this.counter.next++);
      this.#fresh.set(at, id);
      const node = this.order.node(at);
      if (node === undefined)
        throw new EmbeddedInvariantError("sequence: a written node past the write");
      items.push({ id, value: stored(node) });
    }
    if (items.length > 0) this.ops.push({ kind: "nest", parent, spans, items });
    stretch.length = 0;
  }
}

/** The standing-node diff of a tree correction reduced to the subtrees it changes
 * (`component/chunked/subtrees.ts`): its arrays are the reduced write's, its view the nodes it
 * read. */
class Corrected {
  readonly ops: Op[] = [];

  constructor(
    readonly view: readonly Standing[],
    readonly written: readonly Written[],
    readonly matched: readonly (number | undefined)[],
    readonly ids: (ItemId | undefined)[],
    readonly author: Author,
    readonly tie: Tie,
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
        this.tie,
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
    const stack: number[] = [];
    const push = (parent: string): void => {
      const kids = children.get(parent) ?? [];
      for (let at = kids.length - 1; at >= 0; at--) stack.push(kids[at] ?? 0);
    };
    push(ROOT);
    for (let at = stack.pop(); at !== undefined; at = stack.pop()) {
      const entry = keyed[at];
      if (entry === undefined) continue;
      const [key, item] = entry;
      out.push({ key, item, parent: parents.get(item.id.name) });
      push(item.id.name);
    }
    return out;
  }

  /** The ops that take the tree of `chunks` (in router order, in `router`'s keys) and its index
   * chunks `ids` to the flat write `written`, minted under `author`'s `counter`: each sibling
   * array's moves and puts, the write's arrays in pre-order, then drops, then sets
   * ({@link Diff}: `tree`).
   *
   * The view is read where it stands: each node is found through the id index and its item and
   * key by its place in key order, one word an entry, and only a sibling array the write changed
   * is collected, its siblings matched in place from either end of its run, so a write allocates
   * for what it changed. A write in pre-order, as a read gives it, is walked as written; one in
   * any other order is put in pre-order first ({@link Flat.decode}). */
  static diff(
    this: void,
    chunks: readonly Chunk[],
    ids: readonly Ids[],
    written: readonly Value[],
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
  ): Op[] {
    const view = new Viewed(chunks, ids);
    const order = Order.decode(written) ?? new Order(written, Flat.decode(written));
    let marked: Bits;
    try {
      marked = Tree.#matched(order, view);
    } catch (error) {
      throw Tree.#refused(written, view) ?? error;
    }
    const placing = new Placing(view, order, author, tie, counter, router);
    for (const slot of Tree.#dirty(order, view)) placing.array(slot);
    const ops = placing.ops;
    view.drops(marked, ops);
    const walk = new Walk(order, undefined, undefined);
    for (let at = walk.next(); at !== undefined; at = walk.next()) {
      walk.push(undefined);
      const node = order.node(at);
      const id = node === undefined ? undefined : named(node);
      const item = id === undefined ? undefined : view.found(id)?.[1];
      if (node !== undefined && item !== undefined) List.assigned(item, node, NODE, ops);
    }
    return ops;
  }

  /** Each written node's `_id` checked as a read gives it, standing in the view and named once,
   * in pre-order: the entries they name marked. */
  static #matched(order: Order, view: Viewed): Bits {
    const marked = new Bits(view.entries.length);
    let twice: ItemId | undefined;
    const walk = new Walk(order, undefined, undefined);
    for (let at = walk.next(); at !== undefined; at = walk.next()) {
      walk.push(undefined);
      const node = order.node(at) ?? null;
      const id = listed(node, true);
      if (id === undefined) continue;
      const entry = view.entries.find(id);
      if (entry === undefined || !view.stands(entry)) {
        listed(node, false);
        throw List.unheld(id);
      }
      if (marked.set(entry) && twice === undefined) twice = id;
    }
    if (twice !== undefined) throw List.unheld(twice);
    return marked;
  }

  /** A refusal of a write walked as written spelled as a write put in pre-order spells it: a node
   * that names its parent by an `_id` more than one node holds reads the first of them there. */
  static #refused(written: readonly Value[], view: Viewed): unknown {
    try {
      Tree.#matched(new Order(written, Flat.decode(written)), view);
    } catch (error) {
      return error;
    }
    return undefined;
  }

  /** The slots of the sibling arrays the write changed, in pre-order of their parents (0 the
   * roots, `p + 1` node `p`'s children): an array is changed where a node of it is new, moved
   * there, or stands before a sibling it stood after. Every other array keeps each of its nodes'
   * keys and authors nothing. */
  static #dirty(order: Order, view: Viewed): number[] {
    const out: number[] = [];
    const walk = new Walk<Array>(order, undefined, {
      under: "root",
      last: undefined,
      dirty: false,
    });
    for (let at = walk.next(); at !== undefined; at = walk.next()) {
      const node = order.node(at) ?? null;
      const slot = walk.parent === undefined ? 0 : walk.parent + 1;
      const array = walk.frame;
      const stays = view.stays(node, array.under);
      if (stays !== undefined && (array.last === undefined || array.last < stays))
        array.last = stays;
      else if (!array.dirty) {
        array.dirty = true;
        out.push(slot);
      }
      walk.push({ under: named(node) ?? "new", last: undefined, dirty: false });
    }
    return out.sort((a, b) => a - b);
  }

  /** The ops that take the tree of `view` (in `router`'s keys) to `written`, minted under
   * `author`'s `counter`: each sibling array's moves and puts, the write's arrays in order, then
   * drops, then sets; {@link Tree.diff} over the nodes a correction reduced to
   * (`component/chunked/subtrees.ts`). */
  static corrected(
    this: void,
    view: readonly Standing[],
    written: readonly Written[],
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
  ): Op[] {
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
    const placing = new Corrected(view, written, matched, ids, author, tie, counter, router);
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
      if (node !== undefined) List.assigned(node.item, each.value, NODE, ops);
    });
    return ops;
  }
}
