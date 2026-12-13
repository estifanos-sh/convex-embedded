/** {@link Diff} */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Flat, type Placed as Ordered } from "../flat";
import { type Kind, fieldKind } from "../schema";
import { Values } from "../values";
import { Bits } from "./bits";
import type { Chunk } from "./codec";
import { type Item, ItemId, type Placed } from "./items";
import { type Ids } from "./ids";
import type { View } from "./fold";
import { Key, sameRun } from "./key";
import { type Author } from "./author";
import type { KeyMaps } from "./map";
import type { Tie } from "./tie";
import { List, PLAIN } from "./list";
import { type Counter, Mint } from "./mint";
import type { Op } from "./op";
import type { Router } from "./router";
import type { Span } from "./text";
import type { Diff } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Born } from "../../../../../docs/spec/fields/merge.yaml";

export interface Vertex {
  readonly key: Span;
  readonly item: Item;
  readonly parent: ItemId | undefined;
}

const unentered = (): never => {
  throw new EmbeddedInvariantError("sequence: a tree's node with no index entry");
};

const ROOT = "";

const sameId = (a: ItemId | undefined, b: ItemId | undefined): boolean =>
  a === undefined ? b === undefined : b !== undefined && a.name === b.name;

const NODE: readonly string[] = ["_id", "parent"];

const NOWHERE = 0xffffffff;

type Under = ItemId | "root" | "new";

const named = (node: Value): ItemId | undefined => {
  const id = Values.get(node, "_id");
  return typeof id === "string" ? ItemId.decode(id) : undefined;
};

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

const stored = (node: Value, declared: Kind): Value => {
  const value: Record<string, Value> = {};
  for (const [key, held] of Object.entries(Values.object(node) ?? {}))
    if (held !== undefined && !NODE.includes(key) && fieldKind(declared, key) === undefined)
      value[key] = held;
  return value;
};

const partition = (lo: number, hi: number, low: (at: number) => boolean): number => {
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (low(mid)) lo = mid + 1;
    else hi = mid;
  }
  return lo;
};

class Entries {
  readonly #starts: number[] = [];
  readonly #lasts: [number, ItemId][] = [];

  constructor(readonly ids: readonly Ids[]) {
    let total = 0;
    ids.forEach((each, chunk) => {
      this.#starts.push(total);
      total += each.entries.length;
      const last = each.entries[each.entries.length - 1];
      if (last !== undefined) this.#lasts.push([chunk, last.id]);
    });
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

  find(id: ItemId): number | undefined {
    const lasts = this.#lasts;
    const [chunk] =
      lasts[partition(0, lasts.length, (at) => (lasts[at]?.[1].order(id) ?? 0) < 0)] ?? [];
    const entries = chunk === undefined ? undefined : this.ids[chunk]?.entries;
    if (chunk === undefined || entries === undefined) return undefined;
    const at = partition(0, entries.length, (index) => (entries[index]?.id.order(id) ?? 0) < 0);
    return entries[at]?.id.order(id) === 0 ? (this.#starts[chunk] ?? 0) + at : undefined;
  }
}

interface Standings {
  readonly length: number;
  find(id: ItemId): number | undefined;
  stands(entry: number): number | undefined;
  sits(entry: number, under: Under): boolean;
  stays(node: Value, under: Under): number | undefined;
  key(place: number): Span | undefined;
  item(place: number): Item | undefined;
  drops(marked: Bits, ops: Op[]): void;
}

class Viewed implements Standings {
  readonly entries: Entries;
  readonly chunks: readonly Chunk[];
  readonly #router: Router;
  readonly #maps: KeyMaps;
  readonly #starts: number[] = [];
  readonly #known: Bits;
  readonly #standing: Bits;
  readonly #climb: number[] = [];

  constructor(view: View) {
    this.chunks = view.chunks;
    this.#router = view.router;
    this.#maps = view.maps;
    this.entries = new Entries(view.ids);
    for (const each of view.ids)
      for (const entry of each.entries) if (entry.node === undefined) unentered();
    let total = 0;
    for (const chunk of view.chunks) {
      this.#starts.push(total);
      total += Math.min(chunk.text.chars, chunk.items?.length ?? 0);
    }
    this.#starts.push(total);
    this.#known = new Bits(this.entries.length);
    this.#standing = new Bits(this.entries.length);
  }

  get length(): number {
    return this.entries.length;
  }

  find(id: ItemId): number | undefined {
    return this.entries.find(id);
  }

  place(entry: number): number | undefined {
    const placed = this.entries.get(entry);
    const now = placed === undefined ? undefined : this.#maps.standing(placed.run, placed.off);
    if (placed === undefined || now === undefined) return undefined;
    const [run, off] = now;
    const inc = run[0];
    if (inc?.kind !== "inc" || !this.#router.holds(inc.inc)) return undefined;
    const rank = this.#router.rank(inc.inc);
    const router = this.#router;
    const chunks = this.chunks;
    const at = partition(0, chunks.length, (index) => {
      const chunk = chunks[index];
      return chunk !== undefined && router.holds(chunk.inc) && router.rank(chunk.inc) < rank;
    });
    const chunk = chunks[at];
    if (chunk?.inc !== inc.inc) return undefined;
    const index = chunk.text.upper(router, Key.char(run, off)) - 1;
    const seg = chunk.text.segs[index];
    if (seg === undefined || !sameRun(seg.run, run) || off < seg.off) return undefined;
    if (off - seg.off >= seg.len) return undefined;
    const place = chunk.text.before(index) + off - seg.off;
    const items = chunk.items ?? [];
    if (place >= Math.min(chunk.text.chars, items.length)) return undefined;
    if (items[place]?.id.name !== placed.id.name) return undefined;
    return (this.#starts[at] ?? 0) + place;
  }

  key(place: number): Span | undefined {
    return this.at(place)?.[0];
  }

  item(place: number): Item | undefined {
    const chunk = this.#chunk(place);
    return chunk === undefined
      ? undefined
      : this.chunks[chunk]?.items?.[place - (this.#starts[chunk] ?? 0)];
  }

  #chunk(place: number): number | undefined {
    const chunk =
      partition(0, this.#starts.length, (index) => (this.#starts[index] ?? 0) <= place) - 1;
    return chunk < 0 ? undefined : chunk;
  }

  at(place: number): [Span, Item] | undefined {
    const chunk = this.#chunk(place);
    const held = chunk === undefined ? undefined : this.chunks[chunk];
    if (chunk === undefined || held === undefined) return undefined;
    for (const each of List.forward([held], place - (this.#starts[chunk] ?? 0))) return each;
    return undefined;
  }

  parent(entry: number): ItemId | undefined {
    return this.entries.get(entry)?.node?.parent;
  }

  stands(entry: number): number | undefined {
    if (this.#known.get(entry) && !this.#standing.get(entry)) return undefined;
    const stood = this.place(entry);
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
      const held = at === entry ? stood !== undefined : this.place(at) !== undefined;
      if (!held || climb.length > this.entries.length) {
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
    return stands ? stood : undefined;
  }

  sits(entry: number, under: Under): boolean {
    if (under === "new") return false;
    const parent = this.parent(entry);
    return under === "root" ? parent === undefined : sameId(parent, under);
  }

  stays(node: Value, under: Under): number | undefined {
    const id = named(node);
    const entry = id === undefined ? undefined : this.entries.find(id);
    return entry !== undefined && this.sits(entry, under) ? this.place(entry) : undefined;
  }

  drops(marked: Bits, ops: Op[]): void {
    const dropped = new Set<number>();
    const climbed = new Set<number>();
    const nodes: [number, number, number][] = [];
    for (let entry = 0; entry < this.entries.length; entry++) {
      if (marked.get(entry) || this.place(entry) === undefined) continue;
      const parent = this.parent(entry);
      const at = parent === undefined ? undefined : this.entries.find(parent);
      if (parent !== undefined && (at === undefined || !marked.get(at))) continue;
      dropped.add(entry);
      for (let climb = entry; !climbed.has(climb);) {
        climbed.add(climb);
        const named = this.parent(climb);
        const up = named === undefined ? undefined : this.entries.find(named);
        nodes.push([up === undefined ? 0 : up + 1, this.place(climb) ?? NOWHERE, climb]);
        if (up === undefined) break;
        climb = up;
      }
    }
    nodes.sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2]);
    const under = (slot: number): [number, number, number][] =>
      nodes.slice(
        partition(0, nodes.length, (at) => (nodes[at]?.[0] ?? 0) < slot),
        partition(0, nodes.length, (at) => (nodes[at]?.[0] ?? 0) <= slot),
      );
    const stack = under(0)
      .reverse()
      .map(([, , entry]) => entry);
    for (let entry = stack.pop(); entry !== undefined; entry = stack.pop()) {
      const placed = this.entries.get(entry);
      if (dropped.has(entry) && placed !== undefined)
        ops.push({ kind: "drop", id: placed.id, spans: [] });
      for (const [, , child] of under(entry + 1).reverse()) stack.push(child);
    }
  }
}

class Reduced implements Standings {
  readonly #at = new Map<string, number>();

  constructor(readonly nodes: readonly Vertex[]) {
    nodes.forEach((node, at) => this.#at.set(node.item.id.name, at));
  }

  get length(): number {
    return this.nodes.length;
  }

  find(id: ItemId): number | undefined {
    return this.#at.get(id.name);
  }

  stands(entry: number): number | undefined {
    return entry;
  }

  sits(entry: number, under: Under): boolean {
    if (under === "new") return false;
    const parent = this.nodes[entry]?.parent;
    return under === "root" ? parent === undefined : sameId(parent, under);
  }

  stays(node: Value, under: Under): number | undefined {
    const id = named(node);
    const entry = id === undefined ? undefined : this.find(id);
    return entry !== undefined && this.sits(entry, under) ? entry : undefined;
  }

  key(place: number): Span | undefined {
    return this.nodes[place]?.key;
  }

  item(place: number): Item | undefined {
    return this.nodes[place]?.item;
  }

  drops(marked: Bits, ops: Op[]): void {
    this.nodes.forEach((node, entry) => {
      if (marked.get(entry)) return;
      const parent = node.parent === undefined ? undefined : this.find(node.parent);
      if (node.parent === undefined || (parent !== undefined && marked.get(parent)))
        ops.push({ kind: "drop", id: node.item.id, spans: [] });
    });
  }
}

class Order {
  constructor(
    readonly written: readonly Value[],
    readonly sorted?: readonly Ordered[],
  ) {}

  static decode(this: void, written: readonly Value[]): Order | undefined {
    const order = new Order(written);
    const walk = new Walk(order, undefined);
    while (walk.next() !== undefined) walk.push(undefined);
    return walk.unordered ? undefined : order;
  }

  node(at: number): Value | undefined {
    return this.sorted === undefined ? this.written[at] : this.sorted[at]?.[0];
  }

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

class Walk<F> {
  #next = 0;
  readonly #open: [number, F][] = [];
  parent: number | undefined;
  unordered = false;

  constructor(
    readonly order: Order,
    readonly root: F,
  ) {}

  next(): number | undefined {
    const at = this.#next;
    if (this.order.node(at) === undefined) return undefined;
    for (;;) {
      const names = this.order.names(at, this.#top);
      if (names === true) break;
      if (names === undefined || this.#open.pop() === undefined) {
        this.unordered = true;
        return undefined;
      }
    }
    this.#next += 1;
    this.parent = this.#top;
    return at;
  }

  get #top(): number | undefined {
    return this.#open[this.#open.length - 1]?.[0];
  }

  get frame(): F {
    const open = this.#open[this.#open.length - 1];
    return open === undefined ? this.root : open[1];
  }

  push(frame: F): void {
    this.#open.push([this.#next - 1, frame]);
  }
}

interface Array {
  readonly under: Under;
  last: number | undefined;
  stays: number;
  dirty: number | undefined;
}

class Ends {
  lead: number;
  sorted = true;
  after = NOWHERE;
  above: number | undefined;
  before: number | undefined;

  constructor(
    public stays: number,
    public last: number | undefined,
  ) {
    this.lead = stays;
    this.above = stays > 0 ? 0 : undefined;
  }

  stay(place: number): void {
    const rising = this.last === undefined || this.last < place;
    if (this.sorted && rising) this.lead += 1;
    else {
      this.sorted = false;
      this.after = Math.min(this.after, place);
    }
    if (!rising) {
      this.before =
        this.before === undefined ? this.last : Math.max(this.before, this.last ?? this.before);
      this.above = undefined;
    }
    if (this.above === undefined && (this.before === undefined || place > this.before))
      this.above = this.stays;
    this.last = place;
    this.stays += 1;
  }
}

type Role = "edge" | "middle" | "open";

type Member = readonly [number, number, Role];

type Lead =
  | { readonly kind: "closed" }
  | { readonly kind: "held"; readonly member: Member }
  | { readonly kind: "open" };

class Gathered {
  #seen = 0;
  #prefix = 0;
  #lead: Lead = { kind: "closed" };

  gather(ends: Ends, place: number | undefined, slot: number, at: number, out: Member[]): void {
    let role: Role = "open";
    if (place !== undefined) {
      const rank = this.#seen++;
      if (!ends.sorted && rank < ends.lead && place < ends.after && rank === this.#prefix)
        this.#prefix += 1;
      const suffix = ends.above === undefined ? 0 : ends.stays - ends.above;
      role = ends.sorted || rank < this.#prefix || rank >= ends.stays - suffix ? "edge" : "middle";
    }
    const member: Member = [slot, at, role];
    const edge = role === "edge";
    if (edge && this.#lead.kind !== "open") {
      this.#lead = { kind: "held", member };
      return;
    }
    if (!edge && this.#lead.kind === "held") out.push(this.#lead.member);
    this.#lead = edge ? { kind: "closed" } : { kind: "open" };
    out.push(member);
  }
}

interface Matched {
  readonly marked: Bits;
  readonly dirty: readonly (readonly [number, Ends])[];
  readonly sets: Op[];
  readonly refusal: { readonly error: unknown } | undefined;
  readonly kept: ReadonlySet<string>;
}

class Placer {
  readonly ops: Op[] = [];
  readonly #fresh = new Map<number, ItemId>();
  readonly #stretch: [number, ItemId | undefined][] = [];

  constructor(
    readonly view: Standings,
    readonly order: Order,
    readonly author: Author,
    readonly tie: Tie,
    readonly counter: Counter,
    readonly router: Router,
    readonly kept: ReadonlySet<string>,
    readonly declared: Kind,
    readonly news: [ItemId, Value][],
  ) {}

  under(slot: number): ItemId | undefined {
    if (slot === 0) return undefined;
    const node = this.order.node(slot - 1);
    const id = (node === undefined ? undefined : named(node)) ?? this.#fresh.get(slot - 1);
    if (id === undefined)
      throw new EmbeddedInvariantError("sequence: a tree's parent placed before its children");
    return id;
  }

  array(array: readonly Member[]): void {
    const parent = this.under(array[0]?.[0] ?? 0);
    const under = parent ?? "root";
    const place = (at: number): number | undefined => {
      const node = this.order.node(at);
      return node === undefined ? undefined : this.view.stays(node, under);
    };
    const seq: number[] = [];
    for (const [, at, role] of array) {
      const stays = role === "middle" ? place(at) : undefined;
      if (stays !== undefined) seq.push(stays);
    }
    const middle: boolean[] = seq.map(() => false);
    for (const index of List.increasing(seq)) middle[index] = true;
    const stretch = this.#stretch;
    stretch.length = 0;
    let left: Span | undefined;
    let rank = 0;
    for (const [, at, role] of array) {
      const node = this.order.node(at);
      if (node === undefined) continue;
      const kept = role === "edge" || (role === "middle" && (middle[rank++] ?? false));
      const stays = kept ? place(at) : undefined;
      if (stays === undefined) {
        stretch.push([at, named(node)]);
        continue;
      }
      const key = this.view.key(stays);
      this.#flush(parent, left, key);
      left = key;
    }
    this.#flush(parent, left, undefined);
  }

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
    const fresh: [number, ItemId | undefined][] = [];
    stretch.forEach(([at, id], step) => {
      const key: Span = { run: made.run, off: made.off + step, len: 1 };
      if (id !== undefined && !this.kept.has(id.name)) {
        this.ops.push({ kind: "hang", id, parent, spans: [key] });
        return;
      }
      const last = spans[spans.length - 1];
      if (last !== undefined && last.off + last.len === key.off)
        spans[spans.length - 1] = { run: last.run, off: last.off, len: last.len + 1 };
      else spans.push(key);
      fresh.push([at, id]);
    });
    const items: Item[] = [];
    const nodes: [ItemId, Value][] = [];
    for (const [at, kept] of fresh) {
      const id = kept ?? new ItemId(this.author, this.counter.next++);
      this.#fresh.set(at, id);
      const node = this.order.node(at);
      if (node === undefined)
        throw new EmbeddedInvariantError("sequence: a written node past the write");
      items.push({ id, value: stored(node, this.declared) });
      nodes.push([id, node]);
      this.news.push([id, node]);
    }
    if (items.length > 0) {
      this.ops.push({ kind: "nest", parent, spans, items });
      for (const [id, node] of nodes) List.nested(id, undefined, this.declared, node, this.ops);
    }
    stretch.length = 0;
  }
}

export class Tree {
  static render(this: void, chunks: readonly Chunk[], ids: readonly Ids[]): Vertex[] {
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
    const out: Vertex[] = [];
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

  /** {@link Diff} {@link Born} */
  static diff(
    this: void,
    view: View,
    written: readonly Value[],
    author: Author,
    tie: Tie,
    counter: Counter,
    born = false,
    declared: Kind = PLAIN,
    news: [ItemId, Value][] = [],
  ): Op[] {
    return Tree.#diff(
      new Viewed(view),
      written,
      author,
      tie,
      counter,
      view.router,
      born,
      declared,
      news,
    );
  }

  static corrected(
    this: void,
    view: readonly Vertex[],
    written: readonly Value[],
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
    declared: Kind = PLAIN,
  ): Op[] {
    return Tree.#diff(new Reduced(view), written, author, tie, counter, router, false, declared);
  }

  static #diff(
    view: Standings,
    written: readonly Value[],
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
    born: boolean,
    declared: Kind,
    news: [ItemId, Value][] = [],
  ): Op[] {
    const order = Order.decode(written) ?? new Order(written, Flat.decode(written));
    const keeps = born ? author : undefined;
    let matched: Matched;
    try {
      matched = Tree.#matched(order, view, keeps, declared);
    } catch (error) {
      throw Tree.#refused(written, view, keeps, declared) ?? error;
    }
    const placing = new Placer(
      view,
      order,
      author,
      tie,
      counter,
      router,
      matched.kept,
      declared,
      news,
    );
    const arrays = Tree.#arrays(order, view, matched.dirty);
    for (let from = 0; from < arrays.length;) {
      const slot = arrays[from]?.[0];
      let to = from + 1;
      while (to < arrays.length && arrays[to]?.[0] === slot) to++;
      placing.array(arrays.slice(from, to));
      from = to;
    }
    const ops = placing.ops;
    view.drops(matched.marked, ops);
    if (matched.refusal !== undefined) throw matched.refusal.error;
    for (const set of matched.sets) ops.push(set);
    return ops;
  }

  static #matched(
    order: Order,
    view: Standings,
    born: Author | undefined,
    declared: Kind,
  ): Matched {
    const marked = new Bits(view.length);
    const kept = new Set<string>();
    let twice: ItemId | undefined;
    const dirty: [number, Ends][] = [];
    const sets: Op[] = [];
    let refusal: { readonly error: unknown } | undefined;
    const walk = new Walk<Array>(order, {
      under: "root",
      last: undefined,
      stays: 0,
      dirty: undefined,
    });
    for (let at = walk.next(); at !== undefined; at = walk.next()) {
      const node = order.node(at) ?? null;
      const id = listed(node, true);
      let entry: number | undefined;
      let place: number | undefined;
      if (id !== undefined) {
        entry = view.find(id);
        if (entry === undefined && born !== undefined && List.keeps(id.text, born) !== undefined) {
          if (kept.has(id.name) && twice === undefined) twice = id;
          kept.add(id.name);
        } else {
          place = entry === undefined ? undefined : view.stands(entry);
          if (entry === undefined || place === undefined) {
            listed(node, false);
            throw List.unheld(id);
          }
          if (marked.set(entry) && twice === undefined) twice = id;
        }
      }
      const slot = walk.parent === undefined ? 0 : walk.parent + 1;
      const array = walk.frame;
      const stays =
        entry !== undefined && place !== undefined && view.sits(entry, array.under)
          ? place
          : undefined;
      if (stays !== undefined && (array.last === undefined || array.last < stays)) {
        if (array.dirty === undefined) array.stays += 1;
        array.last = stays;
      } else if (array.dirty === undefined) {
        array.dirty = dirty.length;
        dirty.push([slot, new Ends(array.stays, array.last)]);
      }
      if (array.dirty !== undefined && stays !== undefined) dirty[array.dirty]?.[1].stay(stays);
      const item = place === undefined || refusal !== undefined ? undefined : view.item(place);
      if (item !== undefined)
        try {
          List.assigned(item, node, NODE, sets, declared);
        } catch (error) {
          refusal = { error };
        }
      walk.push({ under: id ?? "new", last: undefined, stays: 0, dirty: undefined });
    }
    if (twice !== undefined) throw List.unheld(twice);
    return { marked, dirty: dirty.sort((a, b) => a[0] - b[0]), sets, refusal, kept };
  }

  static #refused(
    written: readonly Value[],
    view: Standings,
    born: Author | undefined,
    declared: Kind,
  ): unknown {
    try {
      Tree.#matched(new Order(written, Flat.decode(written)), view, born, declared);
    } catch (error) {
      return error;
    }
    return undefined;
  }

  static #arrays(
    order: Order,
    view: Standings,
    dirty: readonly (readonly [number, Ends])[],
  ): Member[] {
    const changed = (slot: number): number | undefined => {
      const at = partition(0, dirty.length, (index) => (dirty[index]?.[0] ?? 0) < slot);
      return dirty[at]?.[0] === slot ? at : undefined;
    };
    const gathered = dirty.map(() => new Gathered());
    const out: Member[] = [];
    const walk = new Walk<number | undefined>(order, changed(0));
    for (let at = walk.next(); at !== undefined; at = walk.next()) {
      const index = walk.frame;
      const parent = walk.parent;
      const slot = parent === undefined ? 0 : parent + 1;
      const ends = index === undefined ? undefined : dirty[index]?.[1];
      const gathering = index === undefined ? undefined : gathered[index];
      const node = order.node(at);
      if (ends !== undefined && gathering !== undefined && node !== undefined) {
        const above = parent === undefined ? undefined : order.node(parent);
        const under: Under =
          parent === undefined
            ? "root"
            : ((above === undefined ? undefined : named(above)) ?? "new");
        gathering.gather(ends, view.stays(node, under), slot, at, out);
      }
      walk.push(changed(at + 1));
    }
    return out.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  }
}
