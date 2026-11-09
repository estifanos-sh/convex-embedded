/**
 * A container's view tree ({@link ViewLaw}): its visible leaves in order, with their
 * content, in the visible digest's content-defined pages. A level-`j` page closes after an item
 * whose key's level exceeds `j`, pages of pages up to the first level that closes none, so the
 * shape is a function of the leaves alone and the top digest is the old grammar's tree digest.
 *
 * The tree lives in memory, a page holding its children by reference, shared with every view
 * cloned from it until either writes it (a page a view does not own is copied before it changes).
 * An edit re-chunks, level by level, only the pages whose items it changed and a page after them
 * whose closing item it removed; every other page stays as it was. Digests are taken when a root
 * is read, each new page hashed once, and `persist` writes the pages made since as rows. A version
 * opened from its top item holds every page unloaded, its parent's item carrying its digest,
 * weight and leaf count, until a read steps into it (`Need`, `load`).
 * `crates/sequence/src/v2/view.rs` is the same.
 */
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { EmbeddedInvariantError, EmbeddedUnloadedError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Digest } from "../digest";
import { ID } from "../id";
import { Values } from "../values";
import { Codec } from "./codec";
import { BUDGET, Key, Need, type Nodes, Position, type Tree } from "./store";
import type { View as ViewLaw } from "../../../../../docs/spec/storage/component/versions.md";

/**
 * A leaf: its key (which names it and draws its level), its weight (scalars or items) and its
 * bytes in the grammar.
 */
export interface Leaf {
  readonly key: Uint8Array;
  readonly weight: number;
  readonly bytes: Uint8Array;
  /**
   * What the leaf renders that its bytes hold only as a digest (a mark's value), kept beside them
   * and never hashed.
   */
  readonly data?: Uint8Array | undefined;
  /** Its key's level, `Digest.level(key)`, hashed in `hasher` when not yet known. */
  level(hasher: Hasher): number;
}

/** A value digest's bytes. */
export const DIGEST = 32;

/** The most a varint of a number below 2^53 takes. */
const COUNT = 8;

const SLAB = 4096;

/**
 * Where a grammar puts a leaf's key within its bytes, as Rust's `KEY_AT`: after their tag (a map
 * key's), after a tag and a length (a set member's), at their start (a directory entry).
 */
const KEY_AT = [1, 5, 0] as const;

const invariantLeaf = (): never => {
  throw new EmbeddedInvariantError("sequence: a packed run that holds a page");
};

/** A leaf as a page's row holds it. */
export class Row implements Leaf {
  /** Its key, a view of its bytes where they hold it, so a key is not kept twice. */
  readonly key: Uint8Array;
  #level: number | undefined;
  #bytes: Uint8Array | undefined;
  /**
   * Its bytes but the value digest of its data that ends them, for a row a packed page holds; once
   * known, `trimmed` says whether the others' end with one.
   */
  #head: Uint8Array | undefined;
  #trimmed: boolean | undefined;

  constructor(
    key: Uint8Array,
    readonly weight: number,
    bytes: Uint8Array,
    readonly data: Uint8Array | undefined,
    /** Its key's level, when a page that held it said so. */
    level?: number,
  ) {
    this.key = Row.#within(key, bytes);
    this.#bytes = bytes;
    this.#level = level;
  }

  /** `key` as a view of `bytes` where they hold it, or `key` itself. */
  static #within(key: Uint8Array, bytes: Uint8Array): Uint8Array {
    for (const at of KEY_AT) {
      const end = at + key.length;
      if (end > bytes.length) continue;
      let held = true;
      for (let index = 0; held && index < key.length; index++)
        held = bytes[at + index] === key[index];
      if (held) return bytes.subarray(at, end);
    }
    return key;
  }

  /** A row a packed page holds without its data's value digest, which ends its bytes. */
  static valued(
    this: void,
    key: Uint8Array,
    weight: number,
    head: Uint8Array,
    data: Uint8Array,
    level: number,
  ): Row {
    const row = new Row(key, weight, head, data, level);
    row.#bytes = undefined;
    row.#head = head;
    row.#trimmed = true;
    return row;
  }

  get bytes(): Uint8Array {
    if (this.#bytes === undefined) {
      const head = this.#head;
      if (head === undefined || this.data === undefined)
        throw new EmbeddedInvariantError("sequence: a valued row with no data");
      const digest = new Hasher(Domain.VISIBLE_VALUE).fixed(this.data).finish();
      const bytes = new Uint8Array(head.length + DIGEST);
      bytes.set(head);
      bytes.set(digest, head.length);
      this.#bytes = bytes;
    }
    return this.#bytes;
  }

  /** Its bytes but the value digest of its data that ends them, when they end with one. */
  get head(): Uint8Array | undefined {
    if (this.#head !== undefined) return this.#head;
    if (this.#trimmed === undefined) {
      const head = Row.trim(this);
      this.#trimmed = head !== undefined;
      return head;
    }
    const bytes = this.bytes;
    return this.#trimmed ? bytes.subarray(0, bytes.length - DIGEST) : undefined;
  }

  /** `leaf`'s bytes but the value digest of its data that ends them, when they end with one. */
  static trim(this: void, leaf: Leaf): Uint8Array | undefined {
    const data = leaf.data;
    const bytes = leaf.bytes;
    if (data === undefined || bytes.length < DIGEST) return undefined;
    const cut = bytes.length - DIGEST;
    const digest = new Hasher(Domain.VISIBLE_VALUE).fixed(data).finish();
    for (let at = 0; at < DIGEST; at++) if (bytes[cut + at] !== digest[at]) return undefined;
    return bytes.subarray(0, cut);
  }

  level(hasher: Hasher): number {
    this.#level ??= Digest.level(this.key, hasher);
    return this.#level;
  }
}

/** An item as a page's row holds it: a leaf, or a child page's key. */
export type Node =
  | { readonly kind: "leaf"; readonly leaf: Leaf }
  | { readonly kind: "page"; readonly key: Key };

/**
 * One item of a page's row, with what its parent knows of it: for a level-0 page, its encoded size
 * (`bytes`), which groups pages without reading them, and its first leaf's key where its key's
 * position is anchored elsewhere (a page after the first of its group).
 */
export class Item {
  constructor(
    readonly node: Node,
    readonly digest: Uint8Array | undefined,
    readonly lvl: number,
    readonly weight: number,
    readonly leaves: number,
    readonly bytes = 0,
    readonly first?: Uint8Array,
    /** For a mark view's page, how far past the weight before it its stretches reach (`Slot`). */
    readonly reach = 0,
  ) {}

  /** Whether it names a mark view's page, whose reach it carries. */
  get marks(): boolean {
    return this.node.kind === "page" && this.node.key.position.tree === "marks";
  }

  /** The container its pages are written under, when it names a page. */
  container(): number | undefined {
    return this.node.kind === "page" ? this.node.key.position.container : undefined;
  }

  /**
   * `(0x00 lp(key) u64(weight) lp(bytes) opt(lp(data)) | 0x01 key u64(bytes) opt(lp(first)))
   * opt(digest) u8(lvl) u64(weight) u64(leaves)`, and a mark view's page `u64(reach)`.
   */
  write(out: Bytes): void {
    const node = this.node;
    if (node.kind === "leaf") {
      out.byte(0);
      out.bytes(node.leaf.key);
      out.count(node.leaf.weight);
      out.bytes(node.leaf.bytes);
      Codec.option(out, node.leaf.data, (data) => out.bytes(data));
    } else {
      out.byte(1);
      node.key.write(out);
      out.count(this.bytes);
      Codec.option(out, this.first, (first) => out.bytes(first));
    }
    Codec.option(out, this.digest, (digest) => out.raw(digest));
    out.byte(this.lvl);
    out.count(this.weight);
    out.count(this.leaves);
    if (this.marks) out.count(this.reach);
  }

  static read(this: void, reader: Reader): Item {
    let node: Node;
    let size = 0;
    let first: Uint8Array | undefined;
    if (reader.tag(2) === 0) {
      const key = reader.bytes().slice();
      const weight = Codec.number(reader, "a weight");
      const bytes = reader.bytes().slice();
      const data = Codec.readOption(reader, () => reader.bytes().slice());
      node = { kind: "leaf", leaf: new Row(key, weight, bytes, data) };
    } else {
      node = { kind: "page", key: Key.read(reader) };
      size = Codec.number(reader, "a page's bytes");
      first = Codec.readOption(reader, () => reader.bytes().slice());
    }
    const digest = Codec.readOption(reader, () => reader.take(32).slice());
    const lvl = reader.byte();
    const weight = Codec.number(reader, "a weight");
    const leaves = Codec.number(reader, "a leaf count");
    const reach =
      node.kind === "page" && node.key.position.tree === "marks"
        ? Codec.number(reader, "a reach")
        : 0;
    return new Item(node, digest, lvl, weight, leaves, size, first, reach);
  }
}

/**
 * A stored page: one page's items, or a group of consecutive level-0 pages' (`blocks`, how many
 * items each holds; one page when absent), their items in order.
 */
/** Earlier leaves of a page a leaf's key is spelled against. */
const WINDOW = 8;
/** A leaf's bytes hold its key right after their first byte, and are written without it. */
const KEYED = 1 << 4;
const DATA = 1 << 5;
/** A leaf's bytes end with its data's value digest, and are written without it. */
const VALUED = 1 << 6;

export class ViewPage {
  readonly tree = "view";

  constructor(
    readonly position: Position,
    readonly items: readonly Item[],
    readonly blocks?: readonly number[],
  ) {}

  /**
   * `position (0x00 count (count item*)* | 0x01 count (count leaf*)*)`: each page's items
   * (`Item.write`), or, when every item is a leaf, each page's leaves packed. A leaf is
   * `u8(head) [u64(shared)] lp(key[shared..]) u64(weight) (lp(bytes) | u8(bytes[0])
   * lp(bytes[1 + |key|..])) [lp(data)] u8(lvl)`: `head` names the earlier leaf of the page, at most
   * `WINDOW` back, whose key shares the longest prefix with its own (none when no prefix is shared,
   * the nearest on a tie), whether its bytes hold its key (`KEYED`), whether it has data, and
   * whether its bytes end with its data's value digest (`VALUED`), which is not written: its data
   * gives it. A leaf's digest is not kept: its bytes give it.
   */
  encode(): Uint8Array {
    return Bytes.encode((out) => {
      this.position.write(out);
      const blocks = this.blocks ?? [this.items.length];
      const leaves: (readonly [Leaf, number])[] = [];
      for (const item of this.items)
        if (item.node.kind === "leaf") leaves.push([item.node.leaf, item.lvl]);
      if (leaves.length === this.items.length) {
        out.byte(1);
        ViewPage.#pack(out, blocks, leaves);
        return;
      }
      out.byte(0);
      out.count(blocks.length);
      let at = 0;
      for (const count of blocks) {
        out.count(count);
        for (let item = at; item < at + count; item++) (this.items[item] as Item).write(out);
        at += count;
      }
    });
  }

  /** A leaf's packed size, no prefix shared, and its share of the parent item at twice 2^-5. */
  static entry(this: void, key: number, bytes: number, data: number): number {
    const lp = (len: number): number => {
      let prefix = 1;
      for (let rest = Math.floor(len / 128); rest > 0; rest = Math.floor(rest / 128)) prefix += 1;
      return prefix + len;
    };
    const leaf = 2 + lp(key) + COUNT + lp(bytes) + lp(data) + 1;
    const position = 1 + COUNT + 1 + lp(key);
    const item = 1 + position + 2 * COUNT + 1 + lp(key) + 1 + DIGEST + 1 + 3 * COUNT;
    return leaf + Math.ceil(item * (2 / 32 + leaf / BUDGET));
  }

  /** The encoded size of one page's leaves packed as a row of their own. */
  static size(this: void, leaves: readonly (readonly [Leaf, number])[]): number {
    return Bytes.encode((out) => ViewPage.#pack(out, [leaves.length], leaves)).length;
  }

  static #pack(
    this: void,
    out: Bytes,
    blocks: readonly number[],
    leaves: readonly (readonly [Leaf, number])[],
  ): void {
    out.count(blocks.length);
    let at = 0;
    for (const count of blocks) {
      out.count(count);
      for (let held = 0; held < count; held++) ViewPage.#leaf(out, leaves, at++);
    }
  }

  static #leaf(
    this: void,
    out: Bytes,
    leaves: readonly (readonly [Leaf, number])[],
    at: number,
  ): void {
    const held = leaves[at];
    if (held === undefined) return;
    const [leaf, lvl] = held;
    const key = leaf.key;
    let back = 0;
    let shared = 0;
    for (let distance = 1; distance <= Math.min(WINDOW, at); distance++) {
      const other = (leaves[at - distance] as readonly [Leaf, number])[0].key;
      let common = 0;
      while (common < key.length && common < other.length && key[common] === other[common])
        common += 1;
      if (common > shared) {
        back = distance;
        shared = common;
      }
    }
    const trimmed = leaf instanceof Row ? leaf.head : Row.trim(leaf);
    const bytes = trimmed ?? leaf.bytes;
    let keyed = bytes.length > key.length;
    for (let index = 0; keyed && index < key.length; index++)
      keyed = bytes[1 + index] === key[index];
    let head = back;
    if (keyed) head |= KEYED;
    if (leaf.data !== undefined) head |= DATA;
    if (trimmed !== undefined) head |= VALUED;
    out.byte(head);
    if (back > 0) out.count(shared);
    out.bytes(key.subarray(shared));
    out.count(leaf.weight);
    if (keyed) {
      out.byte(bytes[0] as number);
      out.bytes(bytes.subarray(1 + key.length));
    } else out.bytes(bytes);
    if (leaf.data !== undefined) out.bytes(leaf.data);
    out.byte(lvl);
  }

  static decode(bytes: Uint8Array): ViewPage {
    const reader = new Reader(bytes);
    const position = Position.read(reader);
    const packed = reader.tag(2) === 1;
    const count = reader.count();
    const items: Item[] = [];
    const blocks: number[] = [];
    for (let block = 0; block < count; block++) {
      const held = reader.count();
      blocks.push(held);
      for (let at = 0; at < held; at++)
        items.push(packed ? ViewPage.#unpack(reader, items) : Item.read(reader));
    }
    reader.finish();
    return new ViewPage(position, items, blocks);
  }

  static #unpack(this: void, reader: Reader, before: readonly Item[]): Item {
    const head = reader.byte();
    const back = head & 0x0f;
    if (back > WINDOW || back > before.length || ((head & VALUED) !== 0 && (head & DATA) === 0))
      reader.refuse("a packed leaf's head");
    let prefix: Uint8Array = new Uint8Array(0);
    if (back > 0) {
      const other = (before[before.length - back] as Item).node;
      if (other.kind !== "leaf") reader.refuse("a packed leaf's key");
      const shared = Codec.number(reader, "a packed leaf's key");
      if (shared > other.leaf.key.length) reader.refuse("a packed leaf's key");
      prefix = other.leaf.key.subarray(0, shared);
    }
    const suffix = reader.bytes();
    const key = new Uint8Array(prefix.length + suffix.length);
    key.set(prefix);
    key.set(suffix, prefix.length);
    const weight = Codec.number(reader, "a weight");
    let bytes: Uint8Array;
    if ((head & KEYED) === 0) bytes = reader.bytes().slice();
    else {
      const first = reader.byte();
      const rest = reader.bytes();
      bytes = new Uint8Array(1 + key.length + rest.length);
      bytes[0] = first;
      bytes.set(key, 1);
      bytes.set(rest, 1 + key.length);
    }
    const data = (head & DATA) === 0 ? undefined : reader.bytes().slice();
    const lvl = reader.byte();
    const leaf =
      data !== undefined && (head & VALUED) !== 0
        ? Row.valued(key, weight, bytes, data, lvl)
        : new Row(key, weight, bytes, data, lvl);
    return new Item({ kind: "leaf", leaf }, undefined, lvl, weight, 1);
  }

  /** A run of leaves packed as a page packs them, with no position: `count leaf*`. */
  static writeLeaves(this: void, out: Bytes, leaves: readonly (readonly [Leaf, number])[]): void {
    out.count(leaves.length);
    for (let at = 0; at < leaves.length; at++) ViewPage.#leaf(out, leaves, at);
  }

  static readLeaves(this: void, reader: Reader): Leaf[] {
    const items: Item[] = [];
    const count = Codec.number(reader, "a leaf count");
    for (let at = 0; at < count; at++) items.push(ViewPage.#unpack(reader, items));
    return items.map((item) => (item.node.kind === "leaf" ? item.node.leaf : invariantLeaf()));
  }
}

/** Leaves `from..to` of a view and the leaves that replace them (`View.rewrite`). */
export interface Rewrite {
  readonly from: number;
  readonly to: number;
  readonly leaves: readonly Leaf[];
}

/** How a view's leaves differ from an earlier view's (`View.changes`), in the earlier one's. */
export type Changed =
  | {
      readonly kind: "region";
      readonly from: number;
      readonly to: number;
      readonly leaves: readonly Leaf[];
    }
  | { readonly kind: "leaf"; readonly at: number; readonly before: Leaf; readonly leaf: Leaf };

export class Hashes {
  leaves = 0;
  pages = 0;
  readonly hasher = new Hasher(Domain.VISIBLE_LEAF);
  #slab = new Uint8Array(0);
  #at = 0;

  digest(): Uint8Array {
    if (this.#at === this.#slab.length) {
      this.#slab = new Uint8Array(SLAB);
      this.#at = 0;
    }
    this.#at += DIGEST;
    return this.#slab.subarray(this.#at - DIGEST, this.#at);
  }
}

/**
 * A page in memory: its level, the key of its first leaf (its position's anchor), its items, the
 * key of the stored page that holds it (its own, or a level-0 page's group's; none until it is
 * written), its encoded size there and how many pages that row holds, the view that may change it
 * in place, and what names it while it stands unloaded.
 */
class Block {
  constructor(
    readonly level: number,
    public anchor: Uint8Array,
    public slots: Slot[],
    public stored: Key | undefined,
    public bytes: number,
    public group: number,
    public owner: object,
    public need: Need | undefined,
  ) {}

  /** The edit that took the page out of the tree, once one did. */
  took: object | undefined;

  /** Its items, loaded. */
  get items(): Slot[] {
    if (this.need !== undefined) throw new EmbeddedUnloadedError(this.need);
    return this.slots;
  }
}

/** Level-0 pages of one stored row, the items holding them, and the row that still stands for them. */
interface Group {
  readonly slots: readonly Slot[];
  readonly blocks: readonly Block[];
  readonly kept: Key | undefined;
}

/**
 * One item of a page in memory. Its reach is how far past the weight before it the leaves under it
 * reach: a leaf its weight and its extent (`View.extent`), a page the furthest of its items. In a
 * mark view, whose weights are where stretches start, it is where the furthest stretch under it
 * ends, so a stab descends only into items that reach it (`View.stab`).
 */
class Slot {
  constructor(
    public held: Leaf | Block,
    public digest: Uint8Array | undefined,
    readonly lvl: number,
    readonly weight: number,
    readonly leaves: number,
    readonly reach: number,
  ) {}

  static leaf(leaf: Leaf, lvl: number, tree: Tree): Slot {
    return new Slot(leaf, undefined, lvl, leaf.weight, 1, leaf.weight + View.extent(tree, leaf));
  }

  copy(): Slot {
    return new Slot(this.held, this.digest, this.lvl, this.weight, this.leaves, this.reach);
  }

  /** The key of the first leaf under the item. */
  get first(): Uint8Array {
    const held = this.held;
    return held instanceof Block ? held.anchor : held.key;
  }
}

const EMPTY = new Uint8Array(0);

const sameBytes = (a: Uint8Array, b: Uint8Array): boolean =>
  a.length === b.length && a.every((byte, at) => byte === b[at]);
/** No items, shared, never changed. */
const NONE: readonly Slot[] = [];

/** One container's view tree, by the item naming its top page. */
export class View {
  #top: Slot | undefined;
  /** Keys of rows the tree stopped holding, retired at the next persist. */
  #gone: Key[] | undefined;
  /** Subtrees the tree stopped holding without loading them, dropped at the next persist. */
  #dropped: Key[] | undefined;
  /** What the pages this view may change in place carry as their owner. */
  #owner: object = {};
  /**
   * Every page that stood unloaded, by its stored page's position (a group's level-0 pages in
   * order): loading fills them in place, for every clone.
   */
  #where: Map<string, Block[]> | undefined;
  /** Group rows a level-0 page left, retired by the next persist unless a group stands on them. */
  #loose: Map<string, Key> | undefined;
  /** What `#pageAt` and `#region` answer beside the page or items: its first leaf, the weight before it, the end of a region. */
  #start = 0;
  #weight = 0;
  #end = 0;
  /** The first page the edit took at the level it is at, which its first new page reuses. */
  #spare: Block | undefined;
  /** The page `#take` took last. */
  #took: Block | undefined;
  /** A changed level-0 page's encoded size, measured once a persist: its grouping and its row read it. */
  #sizes: Map<Block, number> | undefined;

  /** Which of the container's views this is: its content, or a rich text's marks. */
  constructor(
    public container: number,
    readonly tree: Tree = "view",
  ) {}

  /** The container's view of kind `tree`. */
  static of(this: void, container: number, tree: Tree): View {
    return new View(container, tree);
  }

  /** The same tree, its pages shared until either view changes them. */
  clone(): View {
    const out = new View(this.container, this.tree);
    out.#top = this.#top?.copy();
    out.#gone = this.#gone === undefined ? undefined : [...this.#gone];
    out.#dropped = this.#dropped === undefined ? undefined : [...this.#dropped];
    out.#loose = this.#loose === undefined ? undefined : new Map(this.#loose);
    out.#where = this.#where;
    this.#owner = {};
    return out;
  }

  get leaves(): number {
    return this.#top?.leaves ?? 0;
  }

  get weight(): number {
    return this.#top?.weight ?? 0;
  }

  /** The top page's level, one less than the tree's height. */
  get height(): number {
    const held = this.#top?.held;
    return held instanceof Block ? held.level + 1 : 0;
  }

  #position(level: number, anchor: Uint8Array): Position {
    return new Position(this.tree, this.container, level, anchor);
  }

  /**
   * A leaf's level: its key's, or for a directory, which nothing hashes into a root, its key's
   * sized by its bytes, so the directory's pages close about every `BUDGET` bytes however large its
   * entries are (`Digest.sized`).
   */
  #level(leaf: Leaf, hasher: Hasher): number {
    if (this.tree !== "directory") return leaf.level(hasher);
    return Digest.sized(leaf.key, leaf.key.length + (leaf.data?.length ?? 0), BUDGET, hasher);
  }

  /** The page `slot` holds, this view's own: copied first when another view shares it. */
  #own(slot: Slot): Block {
    const held = slot.held;
    if (!(held instanceof Block))
      throw new EmbeddedInvariantError("sequence: a view page level out of order");
    if (held.owner === this.#owner) return held;
    const block = new Block(
      held.level,
      held.anchor,
      held.items.map((child) => child.copy()),
      held.stored,
      held.bytes,
      held.group,
      this.#owner,
      undefined,
    );
    slot.held = block;
    return block;
  }

  /** The index of the leaf holding weight `at`. */
  locate(at: number): number | undefined {
    const top = this.#top;
    if (top === undefined || at >= top.weight) return undefined;
    let slot = top;
    let index = 0;
    let before = 0;
    for (;;) {
      const held = slot.held;
      if (!(held instanceof Block)) return index;
      let next: Slot | undefined;
      for (const child of held.items) {
        if (at < before + child.weight) {
          next = child;
          break;
        }
        before += child.weight;
        index += child.leaves;
      }
      if (next === undefined)
        throw new EmbeddedInvariantError("sequence: a view page short of its weight");
      slot = next;
    }
  }

  /**
   * The index of the first leaf `before` is false for, `before` being true for every leaf ahead of
   * those it is false for: one descent, each page's items told apart by their first leaf's key, so
   * it reads one page a level.
   */
  search(before: (key: Uint8Array) => boolean): number {
    let slot = this.#top;
    let index = 0;
    while (slot !== undefined) {
      const held = slot.held;
      if (!(held instanceof Block)) return before(held.key) ? index + 1 : index;
      const items = held.items;
      let low = 0;
      let high = items.length;
      while (low < high) {
        const middle = low + Math.floor((high - low) / 2);
        if (before((items[middle] as Slot).first)) low = middle + 1;
        else high = middle;
      }
      if (low === 0) return index;
      for (let at = 0; at < low - 1; at++) index += (items[at] as Slot).leaves;
      slot = items[low - 1];
    }
    return index;
  }

  /**
   * The stored pages a `search` by each of `befores` steps into unloaded, each once: a reader
   * loads them together, a level a round, rather than one a search.
   */
  unloaded(befores: readonly ((key: Uint8Array) => boolean)[]): Key[] {
    const out = new Map<string, Key>();
    for (const before of befores)
      for (let slot = this.#top; slot !== undefined;) {
        const held = slot.held;
        if (!(held instanceof Block)) break;
        const key = held.need?.key;
        if (key !== undefined) {
          out.set(key.key, key);
          break;
        }
        const items = held.slots;
        let low = 0;
        let high = items.length;
        while (low < high) {
          const middle = low + Math.floor((high - low) / 2);
          const item = items[middle];
          if (item !== undefined && before(item.first)) low = middle + 1;
          else high = middle;
        }
        slot = low === 0 ? undefined : items[low - 1];
      }
    return [...out.values()];
  }

  /** The stored pages a whole read steps into unloaded, each once, below loaded pages only. */
  unread(): Key[] {
    const out = new Map<string, Key>();
    const stack: Slot[] = this.#top === undefined ? [] : [this.#top];
    for (;;) {
      const slot = stack.pop();
      if (slot === undefined) return [...out.values()];
      const held = slot.held;
      if (!(held instanceof Block)) continue;
      const key = held.need?.key;
      if (key !== undefined) out.set(key.key, key);
      else if (held.level > 0) stack.push(...held.slots);
    }
  }

  /** Signal every page a whole read steps into unloaded together, and those below a level a round. */
  whole(): void {
    const [first, ...also] = this.unread();
    if (first !== undefined)
      throw new EmbeddedUnloadedError(Need.page(first, also, [{ view: this }]));
  }

  /**
   * The stored pages a descent to each leaf of `leaves` steps into unloaded, each once: what
   * `replace` at those leaves reads first, so a reader loads them together, a level a round.
   */
  unloadedAt(leaves: readonly number[]): Key[] {
    const out = new Map<string, Key>();
    for (const leaf of leaves)
      for (let slot = this.#top, start = 0; slot !== undefined;) {
        const held = slot.held;
        if (!(held instanceof Block)) break;
        const key = held.need?.key;
        if (key !== undefined) {
          out.set(key.key, key);
          break;
        }
        const items = held.slots;
        let next: Slot | undefined;
        for (let index = 0; index < items.length; index++) {
          next = items[index];
          if (next === undefined || leaf < start + next.leaves) break;
          if (index + 1 < items.length) start += next.leaves;
        }
        slot = next;
      }
    return [...out.values()];
  }

  /**
   * The scalars a leaf covers past where it starts: a mark view's leaf's stretch's length, `u64(len)`
   * after its tag and its two scalars (`v2/marks.ts`); no other tree's leaf covers any.
   */
  static extent(this: void, tree: Tree, leaf: Leaf): number {
    if (tree !== "marks") return 0;
    const bytes = leaf.bytes;
    const at = 1 + 2 * ID;
    if (bytes.length < at + 8) return 0;
    return Number(new DataView(bytes.buffer, bytes.byteOffset + at, 8).getBigUint64(0));
  }

  /**
   * A mark view's leaves meeting `low..high` that `keep` keeps, each `[index, start, leaf]`: those
   * starting before `high` that reach past `low`, read off each item's weight and reach, so it reads
   * only the pages on the paths to them and to the items it steps over.
   */
  stab(low: number, high: number, keep: (leaf: Leaf) => boolean): [number, number, Leaf][] {
    const out: [number, number, Leaf][] = [];
    const top = this.#top;
    if (top !== undefined) View.#stabbed(top, 0, 0, low, high, keep, out);
    return out;
  }

  static #stabbed(
    this: void,
    slot: Slot,
    index: number,
    before: number,
    low: number,
    high: number,
    keep: (leaf: Leaf) => boolean,
    out: [number, number, Leaf][],
  ): void {
    if (before >= high || before + slot.reach <= low) return;
    const held = slot.held;
    if (!(held instanceof Block)) {
      const start = before + slot.weight;
      if (start < high && keep(held)) out.push([index, start, held]);
      return;
    }
    for (const child of held.items) {
      if (before >= high) break;
      View.#stabbed(child, index, before, low, high, keep, out);
      index += child.leaves;
      before += child.weight;
    }
  }

  /**
   * The index of a mark view's first leaf at or after one starting at `start` and keyed `key`, by
   * start and then by key. A leaf's key begins with the scalar it starts on, so a page's anchor tells
   * whether its first leaf starts at `start` without reading it: a page is read only where its first
   * leaf may come before and its last at or after, about one path.
   */
  place(start: number, key: Uint8Array): number {
    const top = this.#top;
    if (top === undefined) return 0;
    return View.#placed([top], 0, start, key) ?? top.leaves;
  }

  /** Where among `slots`, the weight before them `before`, the leaf at (`start`, `key`) goes. */
  static #placed(
    this: void,
    slots: readonly Slot[],
    before: number,
    start: number,
    key: Uint8Array,
  ): number | undefined {
    const scalar = key.length < ID ? undefined : key.subarray(0, ID);
    let index = 0;
    for (const slot of slots) {
      const last = before + slot.weight;
      if (last >= start) {
        const held = slot.held;
        if (!(held instanceof Block)) {
          if (last > start || Values.bytes(held.key, key) >= 0) return index;
        } else {
          const anchor = held.anchor;
          if (
            scalar !== undefined &&
            anchor.length >= ID &&
            sameBytes(anchor.subarray(0, ID), scalar)
          ) {
            if (Values.bytes(anchor, key) >= 0) return index;
          } else if (before >= start) return index;
          const at = View.#placed(held.items, before, start, key);
          if (at !== undefined) return index + at;
        }
      }
      index += slot.leaves;
      before = last;
    }
    return undefined;
  }

  /** Leaves `from..to`, onto `out`: answers the weight before them. */
  span(from: number, to: number, out: Leaf[]): number {
    if (from >= to) return 0;
    let block = this.#pageAt(0, from);
    let at = this.#start;
    let weight = this.#weight;
    let before: number | undefined;
    for (;;) {
      for (const slot of block.items) {
        if (at >= to) break;
        const held = slot.held;
        if (at >= from && !(held instanceof Block)) {
          before ??= weight;
          out.push(held);
        }
        at += slot.leaves;
        weight += slot.weight;
      }
      if (at >= to || at >= this.leaves) break;
      block = this.#pageAt(0, at);
      if (this.#start !== at)
        throw new EmbeddedInvariantError("sequence: view pages that do not tile their level");
      weight = this.#weight;
    }
    return before ?? weight;
  }

  /**
   * The leaves from `from` on, in order, until `each` answers false: each page entered at the leaf
   * it starts from, none ahead of it stepped onto.
   */
  walk(from: number, each: (leaf: Leaf) => boolean): void {
    let at = from;
    while (at < this.leaves) {
      const block = this.#pageAt(0, at);
      const skip = at - this.#start;
      if (skip >= block.items.length)
        throw new EmbeddedInvariantError("sequence: view pages that do not tile their level");
      for (let item = skip; item < block.items.length; item += 1) {
        const held = block.items[item]?.held;
        if (held === undefined || held instanceof Block)
          throw new EmbeddedInvariantError("sequence: a leaf page holding a page");
        if (!each(held)) return;
        at += 1;
      }
    }
  }

  /**
   * The level-`level` page holding leaf `leaf` (the last page for the leaf past the end), the index
   * of its first leaf (`#start`) and the weight before it (`#weight`).
   */
  #pageAt(level: number, leaf: number): Block {
    const top = this.#top?.held;
    if (!(top instanceof Block)) throw new EmbeddedInvariantError("sequence: a view with no page");
    let block = top;
    let start = 0;
    let weight = 0;
    for (;;) {
      if (block.level === level) {
        this.#start = start;
        this.#weight = weight;
        return block;
      }
      const slots = block.items;
      let next: Slot | undefined;
      for (let index = 0; index < slots.length; index++) {
        const child = slots[index] as Slot;
        if (leaf < start + child.leaves || index + 1 === slots.length) {
          next = child;
          break;
        }
        start += child.leaves;
        weight += child.weight;
      }
      const held = next?.held;
      if (!(held instanceof Block))
        throw new EmbeddedInvariantError("sequence: a view page level out of order");
      block = held;
    }
  }

  /**
   * The items of the level-`level` page holding leaf `leaf` (the last page for the leaf past the
   * end), moved out of the tree (its row retired), the page marked taken by `edit` and the index of its
   * first leaf left in `#start`. The pages above it stay as they are, to be replaced by the level
   * above.
   */
  #take(level: number, leaf: number, edit: object): Slot[] {
    const top = this.#top;
    if (top === undefined || !(top.held instanceof Block))
      throw new EmbeddedInvariantError("sequence: a view with no page");
    let block = this.#own(top);
    let start = 0;
    while (block.level !== level) {
      const slots = block.items;
      let index = Math.max(slots.length - 1, 0);
      for (let at = 0; at < slots.length; at++) {
        const child = slots[at] as Slot;
        if (leaf < start + child.leaves || at + 1 === slots.length) {
          index = at;
          break;
        }
        start += child.leaves;
      }
      block = this.#own(slots[index] as Slot);
    }
    const slots = block.slots;
    this.#leave(block);
    block.took = edit;
    this.#took = block;
    this.#start = start;
    return slots;
  }

  /**
   * Apply `edits`, each leaves `from..to` replaced by its own, in order and apart: the edits that
   * meet one level-0 page are one replace of the leaves from the first of them to the last, so each
   * page is rewritten once however many of them it takes. Answers the leaves they took out, in
   * order.
   */
  rewrite(edits: readonly Rewrite[]): Leaf[] {
    const groups: Rewrite[][] = [];
    let end = 0;
    for (const edit of edits) {
      const { from, to } = edit;
      const group = groups.at(-1);
      if (group === undefined || from > end) {
        groups.push([edit]);
        end = this.#ends(from);
      } else group.push(edit);
      end = Math.max(end, this.#ends(Math.max(to - 1, from)));
    }
    const taken: Leaf[][] = [];
    for (const group of groups.reverse()) {
      const from = group[0]?.from ?? 0;
      const to = group.reduce((high, edit) => Math.max(high, edit.to), from);
      const held: Leaf[] = [];
      if (to > from) this.walk(from, (leaf) => held.push(leaf) < to - from);
      const out: Leaf[] = [];
      const took: Leaf[] = [];
      let cursor = from;
      const next = (): Leaf => {
        const leaf = held[cursor - from];
        if (leaf === undefined)
          throw new EmbeddedInvariantError("sequence: a view short of its leaves");
        cursor += 1;
        return leaf;
      };
      for (const edit of group) {
        while (cursor < edit.from) out.push(next());
        while (cursor < edit.to) took.push(next());
        out.push(...edit.leaves);
      }
      while (cursor < to) out.push(next());
      this.replace(from, to, out);
      taken.push(took);
    }
    return taken.reverse().flat();
  }

  /** The index past the last leaf of the level-0 page holding leaf `leaf`: none past an empty view. */
  #ends(leaf: number): number {
    if (!(this.#top?.held instanceof Block)) return 0;
    const block = this.#pageAt(0, leaf);
    return this.#start + block.items.length;
  }

  /**
   * Replace leaves `from..to` by `leaves`. Nothing is hashed here: the pages it makes carry no
   * digest until a root is read (`digest`), which hashes each of them once.
   */
  replace(from: number, to: number, leaves: readonly Leaf[]): void {
    const top = this.#top?.held;
    const old = top instanceof Block ? top.level : undefined;
    const total = this.leaves;
    const hasher = new Hasher(Domain.VISIBLE_LEAF);
    let slots: Slot[] = leaves.map((leaf) => Slot.leaf(leaf, this.#level(leaf, hasher), this.tree));
    let low = from;
    let high = to;
    // What marks the pages this edit takes, at every level.
    const edit = {};
    for (let level = 0; ; level++) {
      let region = slots;
      let start = 0;
      let end = total;
      if (old !== undefined && level <= old) {
        region = this.#region(level, low, high, slots, edit);
        start = this.#start;
        end = this.#end;
      }
      const whole = start === 0 && end >= total;
      if (region.length === 0 && whole) {
        this.#spare = undefined;
        this.#abandon(level, edit);
        this.#top = undefined;
        return;
      }
      // A page closes after an item whose level exceeds the page's; a region that is one page is
      // that page's items as they are.
      const pages: Slot[] = [];
      let open = 0;
      let closed = 0;
      for (let at = 0; at < region.length; at++)
        if ((region[at] as Slot).lvl > level) {
          const items =
            open === 0 && at + 1 === region.length ? region : region.slice(open, at + 1);
          pages.push(this.#page(level, items));
          open = at + 1;
          closed += 1;
        }
      if (open < region.length)
        pages.push(this.#page(level, open === 0 ? region : region.slice(open)));
      this.#spare = undefined;
      if (whole && closed === 0) {
        this.#abandon(level, edit);
        this.#top = pages.pop();
        return;
      }
      slots = pages;
      low = start;
      high = end;
    }
  }

  /**
   * The old tree's pages above `level`, which a tree that now tops out at `level` drops, and each
   * page of `level` under them that the edit did not take, whole.
   */
  #abandon(level: number, edit: object): void {
    const top = this.#top?.held;
    if (!(top instanceof Block) || top.level <= level) return;
    const stack = [top];
    for (;;) {
      const block = stack.pop();
      if (block === undefined) return;
      if (block.level === level || block.need !== undefined) {
        if (block.took !== edit) this.#dropTree(block);
        continue;
      }
      this.#leave(block);
      for (const slot of block.slots) if (slot.held instanceof Block) stack.push(slot.held);
    }
  }

  /**
   * A page the tree stops holding: its row is retired once written. A level-0 page's row is its
   * group's, which the persist that regroups its siblings retires unless a group still stands on it.
   */
  #leave(block: Block): void {
    const stored = block.stored;
    if (stored === undefined) return;
    if (block.level === 0) (this.#loose ??= new Map()).set(stored.key, stored);
    else (this.#gone ??= []).push(stored);
  }

  /** A subtree the tree stops holding, every row of it retired. */
  #dropTree(root: Block): void {
    const stack = [root];
    for (;;) {
      const block = stack.pop();
      if (block === undefined) return;
      if (block.stored === undefined) continue;
      if (block.need !== undefined) {
        if (block.level === 0) this.#leave(block);
        else (this.#dropped ??= []).push(block.stored);
        continue;
      }
      this.#leave(block);
      for (const slot of block.slots) if (slot.held instanceof Block) stack.push(slot.held);
    }
  }

  #region(level: number, low: number, high: number, fresh: Slot[], edit: object): Slot[] {
    const total = this.leaves;
    let slots: readonly Slot[] = fresh;
    let region: Slot[] = [];
    let start: number | undefined;
    let at = 0;
    let placed = false;
    let next = low;
    for (;;) {
      const held = this.#take(level, next, edit);
      const first = this.#start;
      if (start === undefined) {
        start = first;
        this.#spare = this.#took;
      } else if (first < at || (next === at && first !== at))
        throw new EmbeddedInvariantError("sequence: view pages that do not tile their level");
      at = first;
      // The items of this page that fall in the replaced leaves, and where the new go.
      let cutFrom = held.length;
      let cutTo = held.length;
      let put = held.length;
      let offset = at;
      for (let index = 0; index < held.length; index++) {
        const end = offset + (held[index] as Slot).leaves;
        if (offset >= low && put === held.length) put = index;
        if (offset >= low && end <= high && offset < high) {
          cutFrom = Math.min(cutFrom, index);
          cutTo = index + 1;
        }
        offset = end;
      }
      at = offset;
      let added: readonly Slot[] = NONE;
      if (!(placed || (put === held.length && at < low))) {
        placed = true;
        added = slots;
        slots = NONE;
      }
      const gone = Math.max(cutTo - cutFrom, 0);
      const into = gone > 0 ? cutFrom : put;
      // A child page the level below did not take was skipped whole: its subtree leaves.
      for (let index = into; index < into + gone; index++) {
        const child = (held[index] as Slot).held;
        if (child instanceof Block && child.took !== edit) this.#dropTree(child);
      }
      View.#splice(held, into, gone, added);
      if (region.length === 0) region = held;
      else for (const slot of held) region.push(slot);
      if (!placed && at >= low) {
        for (const slot of slots) region.push(slot);
        slots = NONE;
        placed = true;
      }
      const last = region.at(-1);
      const closes = last !== undefined && last.lvl > level;
      if (at >= total || (at >= high && closes)) break;
      // Pages wholly inside the replaced leaves leave whole: the walk goes on from the one
      // holding the last of them, and the level above retires the rest.
      next = at < high ? Math.max(high - 1, at) : at;
    }
    this.#start = start ?? 0;
    this.#end = at;
    return region;
  }

  /**
   * A new page of `slots` at `level`: the first page this level took, emptied by the edit, holds
   * them when there is one, so a page rewritten in place makes no page.
   */
  /** `items` with `gone` items at `into` replaced by `added`, in place. */
  static #splice(items: Slot[], into: number, gone: number, added: readonly Slot[]): void {
    const shift = added.length - gone;
    const length = items.length;
    if (shift > 0) {
      for (let at = 0; at < shift; at++) items.push(items[length - 1] as Slot);
      for (let at = length - 1; at >= into + gone; at--) items[at + shift] = items[at] as Slot;
    } else if (shift < 0) {
      for (let at = into + gone; at < length; at++) items[at + shift] = items[at] as Slot;
      items.length = length + shift;
    }
    for (let at = 0; at < added.length; at++) items[into + at] = added[at] as Slot;
  }

  #page(level: number, slots: Slot[]): Slot {
    const lvl = slots.at(-1)?.lvl ?? 0;
    let weight = 0;
    let leaves = 0;
    let reach = 0;
    for (const slot of slots) {
      reach = Math.max(reach, weight + slot.reach);
      weight += slot.weight;
      leaves += slot.leaves;
    }
    const anchor = slots[0]?.first ?? EMPTY;
    let block = this.#spare;
    this.#spare = undefined;
    if (block === undefined)
      block = new Block(level, anchor, slots, undefined, 0, 1, this.#owner, undefined);
    else {
      block.slots = slots;
      block.anchor = anchor;
      block.stored = undefined;
    }
    return new Slot(block, undefined, lvl, weight, leaves, reach);
  }

  /** `slot`'s digest, hashing the leaves and pages under it that lack theirs. */
  #fill(slot: Slot, hashes: Hashes): Uint8Array {
    if (slot.digest !== undefined) return slot.digest;
    let digest: Uint8Array;
    const held = slot.held;
    if (held instanceof Block) {
      const block = this.#own(slot);
      const digests: Uint8Array[] = [];
      for (const child of block.slots) digests.push(this.#fill(child, hashes));
      hashes.pages += 1;
      digest = Digest.page(block.level, digests, hashes.hasher, hashes.digest());
    } else {
      hashes.leaves += 1;
      digest = Digest.leaf(held.bytes, hashes.hasher, hashes.digest());
    }
    slot.digest = digest;
    return digest;
  }

  /** The tree digest, `tree(L)` of the visible digest, hashing whatever is not yet hashed. */
  digest(hashes: Hashes): Uint8Array {
    const top = this.#top;
    if (top === undefined) return Digest.tree(undefined);
    const id = this.#fill(top, hashes);
    const held = top.held;
    return Digest.tree({ id, level: held instanceof Block ? held.level : 0 });
  }

  /** Visit every leaf in order, building nothing. */
  each(visit: (leaf: Leaf) => void): void {
    const stack: Slot[] = this.#top === undefined ? [] : [this.#top];
    for (;;) {
      const slot = stack.pop();
      if (slot === undefined) return;
      const held = slot.held;
      if (held instanceof Block) {
        const items = held.items;
        for (let at = items.length - 1; at >= 0; at--) stack.push(items[at] as Slot);
      } else visit(held);
    }
  }

  /** Every leaf in order: a whole-value read. */
  all(): Leaf[] {
    const out: Leaf[] = [];
    const stack: Slot[] = this.#top === undefined ? [] : [this.#top];
    for (;;) {
      const slot = stack.pop();
      if (slot === undefined) return out;
      const held = slot.held;
      if (held instanceof Block) {
        const items = held.items;
        for (let at = items.length - 1; at >= 0; at--) stack.push(items[at] as Slot);
      } else out.push(held);
    }
  }

  /**
   * What this view holds otherwise than `before`, a view it was cloned from or that was cloned from
   * it, in `before`'s leaves, ascending: the pages both still share are stepped over whole, and
   * only those either changed are read, the highest first, so the cost is the change's pages and a
   * logarithmic path. A leaf both hold under one key but as another leaf is `leaf`; every other
   * difference is a `region` of `before`'s leaves and the leaves that replace them.
   */
  changes(before: View): Changed[] {
    const out: Changed[] = [];
    View.#changes(
      before.#top === undefined ? [] : [before.#top],
      0,
      this.#top === undefined ? [] : [this.#top],
      out,
    );
    return out;
  }

  static #changes(this: void, a: readonly Slot[], at: number, b: readonly Slot[], out: Changed[]) {
    let start = 0;
    let offset = at;
    for (; start < a.length && start < b.length; start++) {
      const [x, y] = [a[start], b[start]];
      if (x === undefined || x.held !== y?.held) break;
      offset += x.leaves;
    }
    let endA = a.length;
    let endB = b.length;
    while (endA > start && endB > start && a[endA - 1]?.held === b[endB - 1]?.held) {
      endA -= 1;
      endB -= 1;
    }
    const left = a.slice(start, endA);
    const right = b.slice(start, endB);
    if (left.length === 0 && right.length === 0) return;
    const index = new Map<object, number>();
    right.forEach((slot, at) => index.set(slot.held, at));
    const anchors: (readonly [number, number])[] = [];
    let last = -1;
    left.forEach((slot, at) => {
      const other = index.get(slot.held);
      if (other !== undefined && other > last) {
        anchors.push([at, other]);
        last = other;
      }
    });
    if (anchors.length > 0) {
      let fromA = 0;
      let fromB = 0;
      for (const [k, m] of anchors) {
        View.#changes(left.slice(fromA, k), offset, right.slice(fromB, m), out);
        for (const slot of left.slice(fromA, k + 1)) offset += slot.leaves;
        fromA = k + 1;
        fromB = m + 1;
      }
      View.#changes(left.slice(fromA), offset, right.slice(fromB), out);
      return;
    }
    // A shared page may stand a level lower in one view than the other: only the highest pages
    // are opened, so it meets its twin before either is opened.
    const level = (slot: Slot): number =>
      slot.held instanceof Block && slot.held.need === undefined ? slot.held.level : -1;
    const top = Math.max(-1, ...left.map(level), ...right.map(level));
    if (top < 0) {
      View.#leaves(left, offset, right, out);
      return;
    }
    const open = (slots: readonly Slot[]): Slot[] =>
      slots.flatMap((slot) =>
        slot.held instanceof Block && level(slot) === top ? slot.held.items : [slot],
      );
    View.#changes(open(left), offset, open(right), out);
  }

  /**
   * A stretch neither view shares a page of: leaves, and in `a` pages the change took out unread.
   * Leaves of one key are matched in the order both keep.
   */
  static #leaves(this: void, a: readonly Slot[], at: number, b: readonly Slot[], out: Changed[]) {
    const name = (leaf: Leaf): string => String.fromCharCode(...leaf.key);
    const right = new Map<string, number>();
    const leaves: Leaf[] = b.map((slot) => {
      const held = slot.held;
      if (held instanceof Block)
        throw new EmbeddedInvariantError("sequence: a changed page unread");
      right.set(name(held), right.size);
      return held;
    });
    let fromA = 0;
    let fromB = 0;
    let offset = at;
    let start = at;
    const flush = (toA: number, toB: number): void => {
      if (toA > fromA || toB > fromB)
        out.push({ kind: "region", from: start, to: offset, leaves: leaves.slice(fromB, toB) });
    };
    a.forEach((slot, k) => {
      const held = slot.held;
      const other = held instanceof Block ? undefined : right.get(name(held));
      if (held instanceof Block || other === undefined || other < fromB) {
        offset += slot.leaves;
        return;
      }
      flush(k, other);
      const leaf = leaves[other];
      if (leaf === undefined) throw new EmbeddedInvariantError("sequence: a changed leaf unread");
      if (leaf !== held) out.push({ kind: "leaf", at: offset, before: held, leaf });
      offset += 1;
      fromA = k + 1;
      fromB = other + 1;
      start = offset;
    });
    flush(a.length, leaves.length);
  }

  /**
   * Write every page made since the last persist as a row at the store's version (each hashed
   * first), consecutive level-0 pages grouped into rows of about `budget` bytes, and retire the rows
   * the tree stopped holding: the top item as a parent would name it. A level-0 page a group it
   * joins brings in that stands unloaded is a `Need`, raised before anything is written.
   */
  persist(nodes: Nodes, hashes: Hashes, budget = BUDGET): Item | undefined {
    this.#sizes = new Map();
    try {
      return this.#persist(nodes, hashes, budget);
    } finally {
      this.#sizes = undefined;
    }
  }

  #persist(nodes: Nodes, hashes: Hashes, budget: number): Item | undefined {
    const top = this.#top;
    if (top !== undefined) this.#check(top, budget);
    this.digest(hashes);
    for (const key of this.#gone ?? []) nodes.retire(key);
    this.#gone = undefined;
    for (const key of this.#dropped ?? []) nodes.drop(key);
    this.#dropped = undefined;
    const stands = new Set<string>();
    const out = top === undefined ? undefined : this.#store(nodes, top, budget, stands);
    for (const [name, key] of this.#loose ?? []) if (!stands.has(name)) nodes.retire(key);
    this.#loose = undefined;
    return out;
  }

  /**
   * The bytes its level-0 pages encode to, counted until they pass `limit`. A tree
   * read in part stands in rows, as it was opened from, and counts as past any limit: it keeps them.
   */
  content(limit: number): number {
    let total = 0;
    const stack: Slot[] = this.#top === undefined ? [] : [this.#top];
    for (;;) {
      const slot = stack.pop();
      if (slot === undefined || total > limit) return total;
      const held = slot.held;
      if (!(held instanceof Block)) continue;
      if (held.need !== undefined) return Number.POSITIVE_INFINITY;
      if (held.level === 0) total += this.#bytes(held);
      else for (const child of held.items) stack.push(child);
    }
  }

  /**
   * The tree as a directory entry holds it in place of its pages: `opt(digest) count leaf*`, its top
   * page's digest and its leaves packed as a page packs them. Its pages are a function of its leaves,
   * so `readLeaves` builds them again, and the digest spares hashing them.
   */
  writeLeaves(out: Bytes, hashes: Hashes): void {
    this.digest(hashes);
    const top = this.#top;
    Codec.option(out, top?.held instanceof Block ? top.digest : undefined, (digest) =>
      out.raw(digest),
    );
    const leaves: (readonly [Leaf, number])[] = [];
    const stack: Slot[] = top === undefined ? [] : [top];
    for (;;) {
      const slot = stack.pop();
      if (slot === undefined) break;
      const held = slot.held;
      if (held instanceof Block) {
        const items = held.items;
        for (let at = items.length - 1; at >= 0; at--) stack.push(items[at] as Slot);
      } else leaves.push([held, slot.lvl]);
    }
    ViewPage.writeLeaves(out, leaves);
  }

  /** The tree an entry holds as its leaves (`writeLeaves`), its pages written nowhere. */
  static readLeaves(container: number, tree: Tree, reader: Reader): View {
    const digest = Codec.readOption(reader, () => reader.take(32).slice());
    const leaves = ViewPage.readLeaves(reader);
    const view = new View(container, tree);
    if (leaves.length > 0) view.replace(0, 0, leaves);
    const top = view.#top;
    if (top !== undefined && digest !== undefined) top.digest = digest;
    return view;
  }

  /**
   * Forget every row the tree's pages stand in, retiring each in `into` when given: its pages are
   * copied, their digests kept, with no row, so the next persist writes every page and no clone's
   * pages change.
   */
  forget(into: Nodes | undefined): void {
    const keys = new Map<string, Key>(this.#loose ?? []);
    for (const key of this.#gone ?? []) keys.set(key.key, key);
    const stack: Slot[] = this.#top === undefined ? [] : [this.#top];
    for (;;) {
      const slot = stack.pop();
      if (slot === undefined) break;
      const held = slot.held;
      if (!(held instanceof Block)) continue;
      if (held.stored !== undefined) keys.set(held.stored.key, held.stored);
      if (held.level > 0) for (const child of held.items) stack.push(child);
    }
    const dropped = this.#dropped ?? [];
    if (keys.size === 0 && dropped.length === 0) return;
    this.#owner = {};
    this.#top = this.#top === undefined ? undefined : this.#unstored(this.#top);
    this.#gone = undefined;
    this.#loose = undefined;
    this.#dropped = undefined;
    this.#where = undefined;
    if (into === undefined) return;
    for (const key of keys.values()) into.retire(key);
    for (const key of dropped) into.drop(key);
  }

  /** `slot` with every page under it copied and written nowhere. */
  #unstored(slot: Slot): Slot {
    const held = slot.held;
    if (!(held instanceof Block)) return slot.copy();
    const block = new Block(
      held.level,
      held.anchor,
      held.items.map((child) => this.#unstored(child)),
      undefined,
      0,
      1,
      this.#owner,
      undefined,
    );
    return new Slot(block, slot.digest, slot.lvl, slot.weight, slot.leaves, slot.reach);
  }

  /** A level-0 page's encoded size: its row's while it has not changed. */
  #bytes(block: Block): number {
    if (block.stored !== undefined) return block.bytes;
    const measured = this.#sizes?.get(block);
    if (measured !== undefined) return measured;
    const size = ViewPage.size(
      block.items.map((slot) => {
        const held = slot.held;
        if (held instanceof Block)
          throw new EmbeddedInvariantError("sequence: a level-0 view page holding a page");
        const leaf: readonly [Leaf, number] = [held, slot.lvl];
        return leaf;
      }),
    );
    this.#sizes?.set(block, size);
    return size;
  }

  /** A leaf's item, as a page's row holds it. */
  static #item(this: void, slot: Slot): Item {
    const held = slot.held;
    if (held instanceof Block)
      throw new EmbeddedInvariantError("sequence: a level-0 view page holding a page");
    return new Item({ kind: "leaf", leaf: held }, slot.digest, slot.lvl, slot.weight, slot.leaves);
  }

  /**
   * A level-1 page's children in stored rows: consecutive pages, each row as many as fit `budget`
   * bytes (one at least), and whether a group's row still stands for it: every page of it
   * unchanged, and all of that row.
   */
  #groups(slots: readonly Slot[], budget: number): Group[] {
    const out: Group[] = [];
    let open: Block[] = [];
    let held: Slot[] = [];
    let bytes = 0;
    const close = (): void => {
      if (open.length === 0) return;
      const first = open[0]?.stored;
      const kept =
        first !== undefined &&
        open[0]?.group === open.length &&
        open.every((block) => block.stored?.key === first.key)
          ? first
          : undefined;
      out.push({ slots: held, blocks: open, kept });
      open = [];
      held = [];
      bytes = 0;
    };
    for (const slot of slots) {
      const block = slot.held;
      if (!(block instanceof Block))
        throw new EmbeddedInvariantError("sequence: a view page level out of order");
      const size = this.#bytes(block);
      if (open.length > 0 && bytes + size > budget) close();
      open.push(block);
      held.push(slot);
      bytes += size;
    }
    close();
    return out;
  }

  /**
   * Raise one `Need` for every level-0 page the groups `#store` writes would bring in unloaded, each
   * row once, so a persist runs again once for all of them rather than once a page: a group's
   * bounds are its pages' sizes, which an unloaded page's item holds.
   */
  #check(top: Slot, budget: number): void {
    const keys = new Map<string, Key>();
    const stack = [top];
    for (;;) {
      const slot = stack.pop();
      if (slot === undefined) break;
      const held = slot.held;
      if (!(held instanceof Block) || held.stored !== undefined || held.level === 0) continue;
      if (held.level > 1) {
        stack.push(...held.items);
        continue;
      }
      for (const group of this.#groups(held.items, budget))
        if (group.kept === undefined)
          for (const block of group.blocks) {
            const need = block.need;
            if (need === undefined) continue;
            if (need.key === undefined) throw new EmbeddedUnloadedError(need);
            keys.set(need.key.key, need.key);
          }
    }
    const [first, ...also] = keys.values();
    if (first !== undefined) throw new EmbeddedUnloadedError(Need.page(first, also));
  }

  /**
   * The item naming `slot` once its page and every page under it changed since are written. Clones
   * share pages, so a page takes its row only once this view holds it alone (`#own`): a row one
   * persist writes is never named by a tree whose writes it is not staged with.
   */
  #store(nodes: Nodes, slot: Slot, budget: number, stands: Set<string>): Item {
    if (!(slot.held instanceof Block))
      return new Item(
        { kind: "leaf", leaf: slot.held },
        slot.digest,
        slot.lvl,
        slot.weight,
        slot.leaves,
      );
    const held = slot.held.stored === undefined ? this.#own(slot) : slot.held;
    if (held.stored === undefined) {
      if (held.level === 0) this.#group(nodes, [held]);
      else {
        const items: Item[] = [];
        if (held.level === 1)
          for (const group of this.#groups(held.slots, budget)) {
            if (group.kept === undefined)
              this.#group(
                nodes,
                group.slots.map((member) => this.#own(member)),
              );
            else stands.add(group.kept.key);
          }
        for (const child of held.slots) items.push(this.#store(nodes, child, budget, stands));
        const key = nodes.write(new ViewPage(this.#position(held.level, held.anchor), items));
        held.stored = key;
        held.bytes = 0;
      }
    }
    const stored = held.stored;
    if (stored === undefined)
      throw new EmbeddedInvariantError("sequence: a view page its persist did not write");
    if (held.level === 0) stands.add(stored.key);
    return new Item(
      { kind: "page", key: stored },
      slot.digest,
      slot.lvl,
      slot.weight,
      slot.leaves,
      held.level === 0 ? held.bytes : 0,
      sameBytes(held.anchor, stored.position.anchor) ? undefined : held.anchor,
      slot.reach,
    );
  }

  /** Write `blocks`, consecutive level-0 pages, as one row: each takes its key and its size. */
  #group(nodes: Nodes, blocks: readonly Block[]): void {
    const items: Item[] = [];
    const counts: number[] = [];
    const sizes: number[] = [];
    for (const block of blocks) {
      const own = block.items.map((slot) => View.#item(slot));
      counts.push(own.length);
      sizes.push(this.#bytes(block));
      for (const item of own) items.push(item);
    }
    const first = blocks[0];
    if (first === undefined) throw new EmbeddedInvariantError("sequence: an empty view group");
    const key = nodes.write(new ViewPage(this.#position(0, first.anchor), items, counts));
    blocks.forEach((block, at) => {
      if (block.stored !== undefined && block.stored.key !== key.key)
        (this.#loose ??= new Map()).set(block.stored.key, block.stored);
      block.stored = key;
      block.bytes = sizes[at] as number;
      block.group = blocks.length;
    });
  }

  /**
   * The tree a version's top item names, of kind `tree`, every page unloaded until a read steps
   * into it.
   */
  static open(container: number, top: Item | undefined, tree: Tree = "view"): View {
    const view = new View(container, tree);
    if (top !== undefined) view.#top = view.#slot(top, 1);
    return view;
  }

  /** A slot for an item a page names: a leaf, or a page that stands unloaded. */
  #slot(item: Item, group: number): Slot {
    const node = item.node;
    let held: Leaf | Block;
    if (node.kind === "page") {
      const position = node.key.position;
      const block = new Block(
        position.level,
        item.first ?? position.anchor,
        [],
        node.key,
        item.bytes,
        group,
        this.#owner,
        Need.page(node.key),
      );
      const where = (this.#where ??= new Map());
      where.set(position.key, [...(where.get(position.key) ?? []), block]);
      held = block;
    } else held = node.leaf;
    const reach =
      node.kind === "page" ? item.reach : item.weight + View.extent(this.tree, node.leaf);
    return new Slot(held, item.digest, item.lvl, item.weight, item.leaves, reach);
  }

  /** Fill the unloaded page at `key`'s position with its row. Nothing any read answers changes. */
  load(page: ViewPage, key: Key): void {
    const blocks = this.#where?.get(key.position.key);
    if (blocks === undefined || blocks[0]?.need === undefined) return;
    const counts = page.blocks ?? [page.items.length];
    if (counts.length !== blocks.length)
      throw new EmbeddedInvariantError("sequence: a view row that its parent names otherwise");
    let at = 0;
    counts.forEach((count, index) => {
      const block = blocks[index] as Block;
      const items = page.items.slice(at, at + count);
      const groups = new Map<string, number>();
      for (const item of items)
        if (item.node.kind === "page")
          groups.set(item.node.key.key, (groups.get(item.node.key.key) ?? 0) + 1);
      block.slots = items.map((item) =>
        this.#slot(item, item.node.kind === "page" ? (groups.get(item.node.key.key) ?? 1) : 1),
      );
      block.need = undefined;
      at += count;
    });
  }

  /** Whether the tree holds the page at a position loaded. */
  knows(position: Position): boolean {
    const blocks = this.#where?.get(position.key);
    return blocks !== undefined && blocks.every((block) => block.need === undefined);
  }
}
