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
 * items     = (slot zig(counter) value)*        -- one a position, in key order
 * ids       = bool(tree) uv(n) (slot zig(counter) uv(shared) uv(more) element* zig(offset) node?)*
 * node      = opt(slot zig(counter)) uv(k) u32(children)*  -- a tree's: its parent, its heights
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
import { Directory, type Edge, type Shelf as Chunked } from "./directory";
import { Author, type Inc, type Run } from "./key";
import type { Opaque } from "../../../../../docs/spec/fields/kinds.yaml";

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

  /** The id an item's `_id` spells ({@link ItemId.text}), or none for any other string. */
  static decode(this: void, text: string): ItemId | undefined {
    const spelled = /^([dp])(\d+)\.(-?\d+)$/u.exec(text);
    if (spelled === null) return undefined;
    const [, minter, who, counter] = spelled;
    const author = minter === "d" ? Author.device(Number(who)) : Author.deployment(Number(who));
    return new ItemId(author, Number(counter));
  }

  /** The id with the call's own writer read as its index `own`. */
  resolved(own: number): ItemId {
    return this.author.own ? new ItemId(this.author.resolved(own), this.counter) : this;
  }

  write(out: Bytes): void {
    Spelling.slot(out, this.author);
    out.i64(this.counter);
  }

  /** `named`: whether it may name a writer by name, as a record's may and a chunk's or an
   * index's may not. */
  static read(this: void, reader: Reader, named: boolean): ItemId {
    const author = Spelling.readSlot(reader, named);
    return new ItemId(author, reader.i64());
  }
}

export interface Item {
  readonly id: ItemId;
  value: Value;
}

export class Items {
  static write(this: void, out: Bytes, item: Item): void {
    item.id.write(out);
    out.value(item.value);
  }

  static read(this: void, reader: Reader, named: boolean): Item {
    const id = ItemId.read(reader, named);
    return { id, value: reader.value() };
  }
}

/** A tree node's place in its tree: its parent, none for a root, and how many of its live
 * children stand at each height, a leaf's first. */
export class Node {
  constructor(
    public parent: ItemId | undefined,
    public heights: number[] = [],
  ) {}

  /** One for a leaf, else one more than its tallest live child. */
  get height(): number {
    for (let at = this.heights.length - 1; at >= 0; at--)
      if ((this.heights[at] ?? 0) > 0) return at + 2;
    return 1;
  }

  /** A live child's height counted again, from `was` to `now`, zero meaning none. */
  regrown(was: number, now: number): void {
    const before = this.heights[was - 1];
    if (was >= 1 && before !== undefined) this.heights[was - 1] = Math.max(before - 1, 0);
    if (now >= 1) {
      while (this.heights.length < now) this.heights.push(0);
      this.heights[now - 1] = (this.heights[now - 1] ?? 0) + 1;
    }
    while (this.heights[this.heights.length - 1] === 0) this.heights.pop();
  }

  clone(): Node {
    return new Node(this.parent, [...this.heights]);
  }

  write(out: Bytes): void {
    out.bool(this.parent !== undefined);
    this.parent?.write(out);
    out.count(this.heights.length);
    for (const n of this.heights) out.u32(n);
  }

  static read(this: void, reader: Reader): Node {
    const parent = reader.bool() ? ItemId.read(reader, false) : undefined;
    const n = reader.count();
    const heights: number[] = [];
    for (let at = 0; at < n; at++) heights.push(reader.u32());
    return new Node(parent, heights);
  }
}

/** One entry of the id index: an item's id and the key it stood at when the entry was written,
 * and a tree's node. */
export interface Placed {
  readonly id: ItemId;
  readonly run: Run;
  readonly off: number;
  readonly node: Node | undefined;
}

/** An index chunk: its entries in id order. */
export class Ids {
  constructor(
    readonly number: Inc,
    public entries: Placed[],
  ) {}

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

  remove(id: ItemId): void {
    const [found, at] = this.#search(id);
    if (found) this.entries.splice(at, 1);
  }

  write(out: Bytes): void {
    out.bool(this.entries[0]?.node !== undefined);
    out.count(this.entries.length);
    let prev: Placed | undefined;
    for (const entry of this.entries) {
      Ids.place(out, entry, prev);
      prev = entry;
    }
  }

  /** One entry spelled against the one before it in its index chunk. */
  static place(this: void, out: Bytes, entry: Placed, prev: Placed | undefined): void {
    entry.id.write(out);
    Spelling.run(out, entry.run, prev?.run, 0);
    out.i64(entry.off);
    entry.node?.write(out);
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
    );
  }

  static read(this: void, reader: Reader, number: Inc): Ids {
    const tree = reader.bool();
    const n = reader.count();
    const entries: Placed[] = [];
    for (let at = 0; at < n; at++) {
      const id = ItemId.read(reader, false);
      const [run] = Spelling.readRun(reader, entries[entries.length - 1]?.run, [], false);
      const off = reader.i64();
      entries.push({ id, run, off, node: tree ? Node.read(reader) : undefined });
    }
    return new Ids(number, entries);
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
  write: (out, first) => first.write(out),
  read: (reader) => ItemId.read(reader, false),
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
