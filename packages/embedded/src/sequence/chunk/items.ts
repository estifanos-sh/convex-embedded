/**
 * A list's items (build2.md §5, build3.md §8): an item stands at one key of its container's key
 * order, as a char does, so its chunk's segments are its keys and its chunk holds no text; the
 * items section holds each position's id and value. An id is minted at the item's insert, its
 * author's under that author's counter, and kept for life; a move gives the item a new key.
 *
 * The id index finds an item wherever it stands: index chunks of `id → key` entries in id order,
 * found through the index's directory, which the container's head holds beside its router. The
 * index maps id to key, never to chunk, so a re-key need not rewrite every index chunk: a stale key
 * is translated through the re-key's map where an op reads it and written again there, and a fold
 * moves the entries it holds through the re-keys it made.
 *
 * ```text
 * items     = (slot zig(counter) lp(value))*    -- one a position, in key order (`parcel.ts`)
 * ids       = bool(tree) uv(n) (slot zig(counter) uv(shared) uv(more) element* zig(offset) node?
 *             floor)* uv(kept) (slot zig(counter) then floor)* uv(sets) (slot zig(counter)
 *             str(key) rank)*
 * node      = opt(slot zig(counter))              -- a tree's: its parent
 * floor     = opt(rank)                           -- a framed move's (rank.ts)
 * then      = 0 | 1 run zig(offset) | 2 run zig(offset) opt(slot zig(counter))  -- a kept drop,
 *             a list's kept move, a tree's with its parent
 * directory = uv(n) (u32(chunk) slot zig(counter) u32(version) u32(entries))*
 * ```
 *
 * A slot spells an author as a key's place does (`codec.ts`); a chunk or an index names no writer
 * by name, a record's ops may. An entry's key is spelled against the entry before it. A tree's index chunk
 * holds a node beside each entry (arch/writers/wtree.md): its parent and how many of its live
 * children stand at each height, which its ancestor walks and Depth read.
 * `crates/sequence/src/chunk/items.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Spelling } from "./codec";
import { indexed, type Names } from "./names";
import { Directory, type Edge, type Shelf as Chunked } from "./directory";
import { Author, type Inc, type Run } from "./key";
import { Rank } from "./rank";
import type { Slots } from "./slots";
import { Values } from "../values";
import type { Opaque } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Ahead } from "../../../../../docs/spec/sync/peers.yaml";
import type { Holds, Last } from "../../../../../docs/spec/fields/merge.yaml";

const sign = (a: number, b: number): number => (a < b ? -1 : a > b ? 1 : 0);

/** An item's id: its author and the counter its insert took. */
export class ItemId {
  constructor(
    readonly author: Author,
    readonly counter: number,
  ) {}

  order(other: ItemId): number {
    return this.author.order(other.author) || sign(this.counter, other.counter);
  }

  /** The id as a map's key. */
  get name(): string {
    return `${this.#who}:${this.author.minter}:${this.counter}`;
  }

  /** The id as a read gives it, an item's `_id`: `d` for a device's mint or `p` for the
   * deployment's, the writer's index or `n` and its name's place, and the counter
   * ({@link Opaque}). */
  get text(): string {
    return `${this.author.minter === "device" ? "d" : "p"}${this.#who}.${this.counter}`;
  }

  get #who(): string {
    const who = this.author.who;
    return typeof who === "number" ? `${who}` : `n${who.named}`;
  }

  /** The id an item's `_id` spells ({@link ItemId.text}), named or indexed, or none for any other
   * string. `crates/sequence/src/chunk/items.rs` (`ItemId::decode`) is the same: a canonical
   * decimal, a writer within u32, a counter within the safe integers (the wire carries none past). */
  static decode(this: void, text: string): ItemId | undefined {
    const spelled = /^([dp])(n?)(0|[1-9]\d*)\.(0|-?[1-9]\d*)$/u.exec(text);
    if (spelled === null) return undefined;
    const [, minter, name, who, counter] = spelled;
    const place = Number(who);
    const at = Number(counter);
    if (place > 0xffff_ffff || !Number.isSafeInteger(at)) return undefined;
    const writer = name === "n" ? { named: place } : place;
    const author = minter === "d" ? Author.device(writer) : Author.deployment(writer);
    return new ItemId(author, at);
  }

  /** The id with a name read as the index `names` gives its place ({@link Author.resolved}). */
  resolved(names: readonly number[]): ItemId {
    return typeof this.author.who === "number"
      ? this
      : new ItemId(this.author.resolved(names), this.counter);
  }

  write(out: Bytes, names: Names): void {
    Spelling.slot(out, this.author, names);
    out.i64(this.counter);
  }

  static read(this: void, reader: Reader, names: Names): ItemId {
    const author = Spelling.readSlot(reader, names);
    return new ItemId(author, reader.i64());
  }
}

/** An item: its id, its plain keys' value, and the entries of the keys its kind declares, none
 * where it holds none ({@link Holds}). A put's item holds none: the ops after it in its record
 * fill them. */
export interface Item {
  readonly id: ItemId;
  value: Value;
  keyed?: Slots;
}

export class Items {
  static write(this: void, out: Bytes, item: Item, names: Names): void {
    item.id.write(out, names);
    out.value(item.value);
  }

  static read(this: void, reader: Reader, names: Names): Item {
    const id = ItemId.read(reader, names);
    return { id, value: reader.value() };
  }
}

/** A tree node's place in its tree: its parent, none for a root. */
export class Node {
  constructor(public parent: ItemId | undefined) {}

  clone(): Node {
    return new Node(this.parent);
  }

  write(out: Bytes): void {
    out.bool(this.parent !== undefined);
    this.parent?.write(out, indexed());
  }

  static read(this: void, reader: Reader): Node {
    return new Node(reader.bool() ? ItemId.read(reader, indexed()) : undefined);
  }
}

/** One entry of the id index: an item's id and the key it stood at when the entry was written,
 * a tree's node, and the floor the last framed move of it left ({@link Last}). */
export interface Placed {
  readonly id: ItemId;
  readonly run: Run;
  readonly off: number;
  readonly node: Node | undefined;
  readonly floor?: Rank;
}

/** What a move named of a tree's parent: nothing for a list's item, a root, or a node. */
export type Hung =
  | { readonly kind: "list" }
  | { readonly kind: "root" }
  | { readonly kind: "under"; readonly id: ItemId };

/** What a drop or a move left for an item whose put has not folded ({@link Ahead}): no place, or
 * the key the move named, a tree's with the parent it named. */
export type Then =
  | { readonly kind: "drop" }
  | { readonly kind: "move"; readonly run: Run; readonly off: number; readonly parent: Hung };

/** A drop or a move kept for its item's put, in the index chunk the item's id routes to, a framed
 * move's with its rank. */
export interface Kept {
  readonly id: ItemId;
  readonly after: Then;
  readonly rank?: Rank;
}

/** The floor a framed set left at one key of an object item ({@link Last}). */
export interface Assigned {
  readonly id: ItemId;
  readonly key: string;
  readonly rank: Rank;
}

/** An index chunk: its entries in id order, what it keeps for items not put yet, in id order,
 * and the floors framed sets left on its items, by id and key. */
export class Ids {
  constructor(
    readonly number: Inc,
    public entries: Placed[],
    public kept: Kept[] = [],
    public sets: Assigned[] = [],
  ) {}

  #assignedAt(id: ItemId, key: string): readonly [boolean, number] {
    let [lo, hi] = [0, this.sets.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const set = this.sets[mid];
      if (set === undefined) break;
      const order = set.id.order(id) || Values.compare(set.key, key);
      if (order === 0) return [true, mid];
      if (order < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  /** The floor a framed set left at `key` of `id`'s item. */
  assigned(id: ItemId, key: string): Rank | undefined {
    const [found, at] = this.#assignedAt(id, key);
    return found ? this.sets[at]?.rank : undefined;
  }

  /** Leaves `rank` as the floor at `key` of `id`'s item. */
  assign(id: ItemId, key: string, rank: Rank): void {
    const [found, at] = this.#assignedAt(id, key);
    this.sets.splice(at, found ? 1 : 0, { id, key, rank });
  }

  #sought(id: ItemId): readonly [boolean, number] {
    let [lo, hi] = [0, this.kept.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const kept = this.kept[mid];
      if (kept === undefined) break;
      const order = kept.id.order(id);
      if (order === 0) return [true, mid];
      if (order < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  /** What it keeps for `id`'s put. */
  awaits(id: ItemId): Kept | undefined {
    const [found, at] = this.#sought(id);
    return found ? this.kept[at] : undefined;
  }

  /** Keeps `kept` for its item's put, over what it kept of it. */
  keep(kept: Kept): void {
    const [found, at] = this.#sought(kept.id);
    this.kept.splice(at, found ? 1 : 0, kept);
  }

  /** What it kept for `id`'s put, taken out. */
  met(id: ItemId): Kept | undefined {
    const [found, at] = this.#sought(id);
    return found ? this.kept.splice(at, 1)[0] : undefined;
  }

  #search(id: ItemId): readonly [boolean, number] {
    let [lo, hi] = [0, this.entries.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const entry = this.entries[mid];
      if (entry === undefined) break;
      const order = entry.id.order(id);
      if (order === 0) return [true, mid];
      if (order < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  get(id: ItemId): Placed | undefined {
    const [found, at] = this.#search(id);
    return found ? this.entries[at] : undefined;
  }

  /** Writes `id`'s entry, adding it where its id sorts. */
  set(placed: Placed): void {
    const [found, at] = this.#search(placed.id);
    this.entries.splice(at, found ? 1 : 0, placed);
  }

  /** Takes `id`'s entry out, and the floors its sets left: a dropped item takes no set. */
  remove(id: ItemId): void {
    const [found, at] = this.#search(id);
    if (found) this.entries.splice(at, 1);
    const lo = this.sets.findIndex((set) => set.id.order(id) >= 0);
    if (lo < 0) return;
    let hi = lo;
    while (this.sets[hi]?.id.order(id) === 0) hi++;
    this.sets.splice(lo, hi - lo);
  }

  write(out: Bytes): void {
    out.bool(this.entries[0]?.node !== undefined);
    out.count(this.entries.length);
    let prev: Placed | undefined;
    const placed = indexed();
    for (const entry of this.entries) {
      Ids.place(out, entry, prev, placed);
      prev = entry;
    }
    out.count(this.kept.length);
    const moved = indexed();
    for (const kept of this.kept) {
      kept.id.write(out, indexed());
      const then = kept.after;
      if (then.kind === "drop") out.u32(0);
      if (then.kind === "move") {
        out.u32(then.parent.kind === "list" ? 1 : 2);
        Spelling.run(out, then.run, undefined, 0, moved);
        out.i64(then.off);
        if (then.parent.kind !== "list") {
          out.bool(then.parent.kind === "under");
          if (then.parent.kind === "under") then.parent.id.write(out, indexed());
        }
      }
      Ids.#floor(out, kept.rank);
    }
    out.count(this.sets.length);
    for (const set of this.sets) {
      set.id.write(out, indexed());
      out.str(set.key);
      set.rank.write(out);
    }
  }

  /** One entry spelled against the one before it in its index chunk, each tie once through
   * `names`. */
  static place(
    this: void,
    out: Bytes,
    entry: Placed,
    prev: Placed | undefined,
    names: Names,
  ): void {
    entry.id.write(out, names);
    Spelling.run(out, entry.run, prev?.run, 0, names);
    out.i64(entry.off);
    entry.node?.write(out);
    Ids.#floor(out, entry.floor);
  }

  static #floor(this: void, out: Bytes, floor: Rank | undefined): void {
    out.bool(floor !== undefined);
    floor?.write(out);
  }

  static #floored(this: void, reader: Reader): Rank | undefined {
    return reader.bool() ? Rank.read(reader) : undefined;
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  clone(): Ids {
    return new Ids(
      this.number,
      this.entries.map((entry) =>
        entry.node === undefined ? entry : { ...entry, node: entry.node.clone() },
      ),
      [...this.kept],
      [...this.sets],
    );
  }

  static read(this: void, reader: Reader, number: Inc): Ids {
    const tree = reader.bool();
    const n = reader.count();
    const entries: Placed[] = [];
    const placed = indexed();
    for (let at = 0; at < n; at++) {
      const id = ItemId.read(reader, placed);
      const [run] = Spelling.readRun(reader, entries[entries.length - 1]?.run, [], placed);
      const off = reader.i64();
      const node = tree ? Node.read(reader) : undefined;
      const floor = Ids.#floored(reader);
      entries.push(floor === undefined ? { id, run, off, node } : { id, run, off, node, floor });
    }
    const held = reader.count();
    const kept: Kept[] = [];
    const moved = indexed();
    for (let at = 0; at < held; at++) {
      const id = ItemId.read(reader, indexed());
      const tag = reader.tag(3);
      if (tag === 0) {
        const rank = Ids.#floored(reader);
        kept.push(
          rank === undefined
            ? { id, after: { kind: "drop" } }
            : { id, after: { kind: "drop" }, rank },
        );
        continue;
      }
      const [run] = Spelling.readRun(reader, undefined, [], moved);
      const off = reader.i64();
      const parent: Hung =
        tag !== 2
          ? { kind: "list" }
          : reader.bool()
            ? { kind: "under", id: ItemId.read(reader, indexed()) }
            : { kind: "root" };
      const rank = Ids.#floored(reader);
      const after: Then = { kind: "move", run, off, parent };
      kept.push(rank === undefined ? { id, after } : { id, after, rank });
    }
    const assigned = reader.count();
    const sets: Assigned[] = [];
    for (let at = 0; at < assigned; at++) {
      const id = ItemId.read(reader, indexed());
      const key = reader.str();
      sets.push({ id, key, rank: Rank.read(reader) });
    }
    return new Ids(number, entries, kept, sets);
  }

  static decode(this: void, bytes: Uint8Array, number: Inc): Ids {
    const reader = new Reader(bytes);
    const ids = Ids.read(reader, number);
    reader.finish();
    return ids;
  }
}

const names: Edge<ItemId, ItemId> = {
  order: (first, id) => first.order(id),
  write: (out, first) => first.write(out, indexed()),
  read: (reader) => ItemId.read(reader, indexed()),
};

export type Shelf = Chunked<ItemId>;

/** The id index's directory: its chunks in id order, the first holding every id below the
 * second's first. */
export class Index extends Directory<ItemId, ItemId> {
  constructor(shelves: Shelf[] = []) {
    super(names, shelves);
  }

  clone(): Index {
    return new Index(this.copied());
  }

  static read(this: void, reader: Reader): Index {
    return new Index(Directory.shelved(reader, names));
  }
}
