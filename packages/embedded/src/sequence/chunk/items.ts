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
 * A slot spells an author as a key's place does (`codec.ts`); a chunk or an index names no `own`,
 * a record's ops may. An entry's key is spelled against the entry before it. A tree's index chunk
 * holds a node beside each entry (arch/writers/wtree.md): its parent and how many of its live
 * children stand at each height, which its ancestor walks and Depth read.
 * `crates/sequence/src/chunk/items.rs` is the same.
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Spelling } from "./codec";
import type { Author, Inc, Run } from "./key";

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
    return `${this.author.who}:${this.author.minter}:${this.counter}`;
  }

  /** The id with `own` read as the writer's index. */
  resolved(own: number): ItemId {
    return this.author.who === "own" ? new ItemId(this.author.resolved(own), this.counter) : this;
  }

  write(out: Bytes): void {
    Spelling.slot(out, this.author);
    out.i64(this.counter);
  }

  /** `own`: whether it may name `own`, as a record's may and a chunk's or an index's may not. */
  static read(this: void, reader: Reader, own: boolean): ItemId {
    const author = Spelling.readSlot(reader, own);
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

  static read(this: void, reader: Reader, own: boolean): Item {
    const id = ItemId.read(reader, own);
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

/** One index chunk as the directory names it: its number, the least id it may hold, the fold that
 * last wrote it and its entries. */
export interface Shelf {
  readonly number: Inc;
  readonly first: ItemId;
  version: number;
  entries: number;
}

const unshelved = (): never => {
  throw new EmbeddedInvariantError("sequence: the id index's directory holds no chunk");
};

/** The id index's directory: its chunks in id order, the first holding every id below the
 * second's first, and each chunk's place in that order by its number. */
export class Index {
  readonly #ranks = new Map<Inc, number>();

  constructor(readonly shelves: Shelf[] = []) {
    shelves.forEach((shelf, rank) => this.#ranks.set(shelf.number, rank));
  }

  /** The index chunk that holds `id` if any does. */
  find(id: ItemId): Inc {
    let [lo, hi] = [0, this.shelves.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const shelf = this.shelves[mid];
      if (shelf === undefined) break;
      if (shelf.first.order(id) <= 0) lo = mid + 1;
      else hi = mid;
    }
    return (this.shelves[Math.max(lo - 1, 0)] ?? unshelved()).number;
  }

  shelf(number: Inc): Shelf {
    return this.shelves[this.#ranks.get(number) ?? unshelved()] ?? unshelved();
  }

  /** An index chunk split after `number`, the new one holding ids from `first`. */
  seat(number: Inc, made: Shelf): void {
    const at = (this.#ranks.get(number) ?? unshelved()) + 1;
    this.shelves.splice(at, 0, made);
    for (let rank = at; rank < this.shelves.length; rank++) {
      const shelf = this.shelves[rank];
      if (shelf !== undefined) this.#ranks.set(shelf.number, rank);
    }
  }

  clone(): Index {
    return new Index(this.shelves.map((shelf) => ({ ...shelf })));
  }

  write(out: Bytes): void {
    out.count(this.shelves.length);
    for (const shelf of this.shelves) {
      out.u32(shelf.number);
      shelf.first.write(out);
      out.u32(shelf.version);
      out.u32(shelf.entries);
    }
  }

  static read(this: void, reader: Reader): Index {
    const n = reader.count();
    const shelves: Shelf[] = [];
    for (let at = 0; at < n; at++) {
      const number = reader.u32();
      const first = ItemId.read(reader, false);
      shelves.push({ number, first, version: reader.u32(), entries: reader.u32() });
    }
    return new Index(shelves);
  }
}
