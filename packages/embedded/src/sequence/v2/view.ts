/**
 * A container's view tree (architecture v2 §3.2): its visible leaves in order, with their content,
 * in the content-defined pages of protocol §2.5. A level-`j` page closes after an item whose key's
 * level exceeds `j`, pages of pages up to the first level that closes none, so the shape is a
 * function of the leaves alone and the top digest is the old grammar's tree digest.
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
import { Codec } from "./codec";
import { Key, Need, type Nodes, Position, type Tree } from "./store";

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

/** A leaf as a page's row holds it. */
export class Row implements Leaf {
  #level: number | undefined;

  constructor(
    readonly key: Uint8Array,
    readonly weight: number,
    readonly bytes: Uint8Array,
    readonly data: Uint8Array | undefined,
  ) {}

  level(hasher: Hasher): number {
    this.#level ??= Digest.level(this.key, hasher);
    return this.#level;
  }
}

/** An item as a page's row holds it: a leaf, or a child page's key. */
export type Node =
  | { readonly kind: "leaf"; readonly leaf: Leaf }
  | { readonly kind: "page"; readonly key: Key };

/** One item of a page's row, with what its parent knows of it. */
export class Item {
  constructor(
    readonly node: Node,
    readonly digest: Uint8Array | undefined,
    readonly lvl: number,
    readonly weight: number,
    readonly leaves: number,
  ) {}

  /**
   * `(0x00 lp(key) u64(weight) lp(bytes) opt(lp(data)) | 0x01 key) opt(digest) u8(lvl) u64(weight)
   * u64(leaves)`.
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
    }
    Codec.option(out, this.digest, (digest) => out.raw(digest));
    out.byte(this.lvl);
    out.count(this.weight);
    out.count(this.leaves);
  }

  static read(this: void, reader: Reader): Item {
    let node: Node;
    if (reader.tag(2) === 0) {
      const key = reader.bytes().slice();
      const weight = Codec.number(reader, "a weight");
      const bytes = reader.bytes().slice();
      const data = Codec.readOption(reader, () => reader.bytes().slice());
      node = { kind: "leaf", leaf: new Row(key, weight, bytes, data) };
    } else node = { kind: "page", key: Key.read(reader) };
    const digest = Codec.readOption(reader, () => reader.take(32).slice());
    const lvl = reader.byte();
    const weight = Codec.number(reader, "a weight");
    return new Item(node, digest, lvl, weight, Codec.number(reader, "a leaf count"));
  }
}

export class ViewPage {
  readonly tree = "view";

  constructor(
    readonly position: Position,
    readonly items: readonly Item[],
  ) {}

  /**
   * `position count item*`, `item := (0x00 lp(key) u64(weight) lp(bytes) opt(lp(data)) | 0x01 key)
   * opt(digest) u8(lvl) u64(weight) u64(leaves)`.
   */
  encode(): Uint8Array {
    return Bytes.encode((out) => {
      this.position.write(out);
      out.count(this.items.length);
      for (const item of this.items) item.write(out);
    });
  }

  static decode(bytes: Uint8Array): ViewPage {
    const reader = new Reader(bytes);
    const position = Position.read(reader);
    const count = reader.count();
    const items: Item[] = [];
    for (let at = 0; at < count; at++) items.push(Item.read(reader));
    reader.finish();
    return new ViewPage(position, items);
  }
}

/** Leaves and pages hashed. */
export class Hashes {
  leaves = 0;
  pages = 0;
}

/**
 * A page in memory: its level, the key of its first leaf (its position's anchor), its items, the
 * version its row was written at (none before it is), the view that may change it in place, and
 * what names it while it stands unloaded.
 */
class Block {
  constructor(
    readonly level: number,
    public anchor: Uint8Array,
    public slots: Slot[],
    public written: number | undefined,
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

/** One item of a page in memory. */
class Slot {
  constructor(
    public held: Leaf | Block,
    public digest: Uint8Array | undefined,
    readonly lvl: number,
    readonly weight: number,
    readonly leaves: number,
  ) {}

  static leaf(leaf: Leaf, lvl: number): Slot {
    return new Slot(leaf, undefined, lvl, leaf.weight, 1);
  }

  copy(): Slot {
    return new Slot(this.held, this.digest, this.lvl, this.weight, this.leaves);
  }

  /** The key of the first leaf under the item. */
  get first(): Uint8Array {
    const held = this.held;
    return held instanceof Block ? held.anchor : held.key;
  }
}

const EMPTY = new Uint8Array(0);
/** No items, shared, never changed. */
const NONE: readonly Slot[] = [];

/** One container's view tree, by the item naming its top page. */
export class View {
  #top: Slot | undefined;
  /** Keys of rows the tree stopped holding, retired at the next persist. */
  #gone: Key[] = [];
  /** Subtrees the tree stopped holding without loading them, dropped at the next persist. */
  #dropped: Key[] = [];
  /** What the pages this view may change in place carry as their owner. */
  #owner: object = {};
  /** Every page that stood unloaded, by position: loading fills it in place, for every clone. */
  #where = new Map<string, Block>();
  /** What `#pageAt` and `#region` answer beside the page or items: its first leaf, the weight before it, the end of a region. */
  #start = 0;
  #weight = 0;
  #end = 0;
  /** The first page the edit took at the level it is at, which its first new page reuses. */
  #spare: Block | undefined;
  /** The page `#take` took last. */
  #took: Block | undefined;
  /** The hash every leaf, level and page digest is taken in, made when first needed. */
  #hashing: Hasher | undefined;

  /** Which of the container's views this is: its content, or a rich text's marks. */
  constructor(
    readonly container: number,
    readonly tree: Tree = "view",
  ) {}

  /** The container's view of kind `tree`. */
  static of(this: void, container: number, tree: Tree): View {
    return new View(container, tree);
  }

  #hasher(): Hasher {
    this.#hashing ??= new Hasher(Domain.VISIBLE_LEAF);
    return this.#hashing;
  }

  /** The same tree, its pages shared until either view changes them. */
  clone(): View {
    const out = new View(this.container, this.tree);
    out.#top = this.#top?.copy();
    out.#gone = [...this.#gone];
    out.#dropped = [...this.#dropped];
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
      held.written,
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

  /** Leaves `from..to`, onto `out`: answers the weight before them. */
  span(from: number, to: number, out: Leaf[]): number {
    if (from >= to) return 0;
    let block = this.#pageAt(0, from);
    let at = this.#start;
    let weight = this.#weight;
    let before: number | undefined;
    for (;;) {
      for (const slot of block.items) {
        const held = slot.held;
        if (at >= from && at < to && !(held instanceof Block)) {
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
    if (block.written !== undefined)
      this.#gone.push(new Key(this.#position(level, block.anchor), block.written));
    block.took = edit;
    this.#took = block;
    this.#start = start;
    return slots;
  }

  /**
   * Replace leaves `from..to` by `leaves`. Nothing is hashed here: the pages it makes carry no
   * digest until a root is read (`digest`), which hashes each of them once.
   */
  replace(from: number, to: number, leaves: readonly Leaf[]): void {
    const top = this.#top?.held;
    const old = top instanceof Block ? top.level : undefined;
    const total = this.leaves;
    const hasher = this.#hasher();
    let slots: Slot[] = leaves.map((leaf) => Slot.leaf(leaf, leaf.level(hasher)));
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

  /** A page the tree stops holding: its row is retired once written. */
  #leave(block: Block): void {
    if (block.written !== undefined)
      this.#gone.push(new Key(this.#position(block.level, block.anchor), block.written));
  }

  /** A subtree the tree stops holding, every row of it retired. */
  #dropTree(root: Block): void {
    const stack = [root];
    for (;;) {
      const block = stack.pop();
      if (block === undefined) return;
      if (block.written === undefined) continue;
      if (block.need !== undefined) {
        this.#dropped.push(new Key(this.#position(block.level, block.anchor), block.written));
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
    for (const slot of slots) {
      weight += slot.weight;
      leaves += slot.leaves;
    }
    const anchor = slots[0]?.first ?? EMPTY;
    let block = this.#spare;
    this.#spare = undefined;
    if (block === undefined)
      block = new Block(level, anchor, slots, undefined, this.#owner, undefined);
    else {
      block.slots = slots;
      block.anchor = anchor;
      block.written = undefined;
    }
    return new Slot(block, undefined, lvl, weight, leaves);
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
      digest = Digest.page(block.level, digests, this.#hasher());
    } else {
      hashes.leaves += 1;
      digest = Digest.leaf(held.bytes, this.#hasher());
    }
    slot.digest = digest;
    return digest;
  }

  /** The tree digest, `tree(L)` of protocol §2.5, hashing whatever is not yet hashed. */
  digest(hashes: Hashes): Uint8Array {
    const top = this.#top;
    if (top === undefined) return Digest.tree(undefined);
    const id = this.#fill(top, hashes);
    const held = top.held;
    return Digest.tree({ id, level: held instanceof Block ? held.level : 0 });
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
   * Write every page made since the last persist as a row at the store's version (each hashed
   * first), and retire the rows the tree stopped holding: the top item as a parent would name it.
   */
  persist(nodes: Nodes, hashes: Hashes): Item | undefined {
    for (const key of this.#gone) nodes.retire(key);
    this.#gone = [];
    for (const key of this.#dropped) nodes.drop(key);
    this.#dropped = [];
    this.digest(hashes);
    const top = this.#top;
    return top === undefined ? undefined : this.#store(nodes, top);
  }

  #store(nodes: Nodes, slot: Slot): Item {
    const held = slot.held;
    let node: Node;
    if (held instanceof Block) {
      const position = this.#position(held.level, held.anchor);
      let key: Key;
      if (held.written === undefined) {
        const items = held.slots.map((child) => this.#store(nodes, child));
        key = nodes.write(new ViewPage(position, items));
        held.written = key.version;
      } else key = new Key(position, held.written);
      node = { kind: "page", key };
    } else node = { kind: "leaf", leaf: held };
    return new Item(node, slot.digest, slot.lvl, slot.weight, slot.leaves);
  }

  /**
   * The tree a version's top item names, of kind `tree`, every page unloaded until a read steps
   * into it.
   */
  static open(container: number, top: Item | undefined, tree: Tree = "view"): View {
    const view = new View(container, tree);
    if (top !== undefined) view.#top = view.#slot(top);
    return view;
  }

  /** A slot for an item a page names: a leaf, or a page that stands unloaded. */
  #slot(item: Item): Slot {
    const node = item.node;
    let held: Leaf | Block;
    if (node.kind === "page") {
      const position = node.key.position;
      const block = new Block(
        position.level,
        position.anchor,
        [],
        node.key.version,
        this.#owner,
        Need.page(node.key),
      );
      this.#where.set(position.key, block);
      held = block;
    } else held = node.leaf;
    return new Slot(held, item.digest, item.lvl, item.weight, item.leaves);
  }

  /** Fill the unloaded page at `key`'s position with its row. Nothing any read answers changes. */
  load(page: ViewPage, key: Key): void {
    const block = this.#where.get(key.position.key);
    if (block === undefined || block.need === undefined) return;
    block.slots = page.items.map((item) => this.#slot(item));
    block.need = undefined;
  }

  /** Whether the tree holds the page at a position loaded. */
  knows(position: Position): boolean {
    const block = this.#where.get(position.key);
    return block !== undefined && block.need === undefined;
  }
}
