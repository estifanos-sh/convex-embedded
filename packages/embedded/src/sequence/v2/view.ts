/**
 * A container's view tree (architecture v2 §3.2): its visible leaves in order, with their content,
 * in the content-defined pages of protocol §2.5. A level-`j` page closes after an item whose key's
 * level exceeds `j`, pages of pages up to the first level that closes none, so the shape is a
 * function of the leaves alone and the top digest is the old grammar's tree digest. A page is a row
 * at its position (level and first leaf key) and names its children's exact keys and digests. An
 * edit re-chunks, level by level, only the pages whose items it changed and a page after them
 * whose closing item it removed, and writes them; an unchanged page keeps its row. Digests are
 * taken when a writer asks for them: a canonical step hashes the pages it wrote, and a fold that
 * only reads values hashes nothing. `crates/sequence/src/v2/view.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Digest } from "../digest";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Codec } from "./codec";
import { Key, type Nodes, type Page, Pages, Position } from "./store";

/**
 * A leaf: its key (which names it and draws its level), its weight (scalars or items) and its
 * bytes in the grammar.
 */
export interface Leaf {
  readonly key: Uint8Array;
  readonly weight: number;
  readonly bytes: Uint8Array;
}

export type Node =
  | { readonly kind: "leaf"; readonly leaf: Leaf }
  | { readonly kind: "page"; readonly key: Key };

/** One item of a page: a leaf, or a child page with what its parent knows of it. */
export class Item {
  constructor(
    readonly node: Node,
    readonly digest: Uint8Array | undefined,
    readonly lvl: number,
    readonly weight: number,
    readonly leaves: number,
  ) {}

  static leaf(leaf: Leaf, hashes: Hashes | undefined): Item {
    let digest: Uint8Array | undefined;
    if (hashes !== undefined) {
      hashes.leaves += 1;
      digest = Digest.leaf(leaf.bytes);
    }
    return new Item({ kind: "leaf", leaf }, digest, Digest.level(leaf.key), leaf.weight, 1);
  }

  /** The key of the first leaf under the item. */
  get first(): Uint8Array {
    return this.node.kind === "leaf" ? this.node.leaf.key : this.node.key.position.anchor;
  }
}

export class ViewPage {
  readonly tree = "view";

  constructor(
    readonly position: Position,
    readonly items: readonly Item[],
  ) {}

  /**
   * `position count item*`, `item := (0x00 lp(key) u64(weight) lp(bytes) | 0x01 key)
   * opt(digest) u8(lvl) u64(weight) u64(leaves)`.
   */
  encode(): Uint8Array {
    return Bytes.encode((out) => {
      this.position.write(out);
      out.count(this.items.length);
      for (const item of this.items) {
        const node = item.node;
        if (node.kind === "leaf") {
          out.byte(0);
          out.bytes(node.leaf.key);
          out.count(node.leaf.weight);
          out.bytes(node.leaf.bytes);
        } else {
          out.byte(1);
          node.key.write(out);
        }
        Codec.option(out, item.digest, (digest) => out.raw(digest));
        out.byte(item.lvl);
        out.count(item.weight);
        out.count(item.leaves);
      }
    });
  }

  static decode(bytes: Uint8Array): ViewPage {
    const reader = new Reader(bytes);
    const position = Position.read(reader);
    const count = reader.count();
    const items: Item[] = [];
    for (let at = 0; at < count; at++) {
      let node: Node;
      if (reader.tag(2) === 0) {
        const key = reader.bytes().slice();
        const weight = Codec.number(reader, "a weight");
        node = { kind: "leaf", leaf: { key, weight, bytes: reader.bytes().slice() } };
      } else node = { kind: "page", key: Key.read(reader) };
      const digest = Codec.readOption(reader, () => reader.take(32).slice());
      const lvl = reader.byte();
      const weight = Codec.number(reader, "a weight");
      items.push(new Item(node, digest, lvl, weight, Codec.number(reader, "a leaf count")));
    }
    reader.finish();
    return new ViewPage(position, items);
  }
}

/** Leaves and pages hashed. */
export class Hashes {
  leaves = 0;
  pages = 0;
}

/** One container's view tree, by the item naming its top page. */
export class View {
  constructor(
    readonly container: number,
    public top?: Item,
  ) {}

  get leaves(): number {
    return this.top?.leaves ?? 0;
  }

  get weight(): number {
    return this.top?.weight ?? 0;
  }

  /** The top page's level, one less than the tree's height. */
  get height(): number {
    const top = this.top;
    return top?.node.kind === "page" ? top.node.key.position.level + 1 : 0;
  }

  static #page(this: void, nodes: Nodes, key: Key): ViewPage {
    return Pages.view(nodes.read(key));
  }

  /** The leaf holding weight `at`: its index, the weight before it, and the leaf. */
  locate(nodes: Nodes, at: number): readonly [number, number, Leaf] | undefined {
    const top = this.top;
    if (top === undefined || at >= top.weight) return undefined;
    let item = top;
    let index = 0;
    let before = 0;
    for (;;) {
      const node = item.node;
      if (node.kind === "leaf") return [index, before, node.leaf];
      let next: Item | undefined;
      for (const child of View.#page(nodes, node.key).items) {
        if (at < before + child.weight) {
          next = child;
          break;
        }
        before += child.weight;
        index += child.leaves;
      }
      if (next === undefined)
        throw new EmbeddedInvariantError("sequence: a view page short of its weight");
      item = next;
    }
  }

  /** The leaf at `index`, and the weight before it. */
  leaf(nodes: Nodes, index: number): readonly [number, Leaf] | undefined {
    const top = this.top;
    if (top === undefined || index >= top.leaves) return undefined;
    let item = top;
    let left = index;
    let before = 0;
    for (;;) {
      const node = item.node;
      if (node.kind === "leaf") return [before, node.leaf];
      let next: Item | undefined;
      for (const child of View.#page(nodes, node.key).items) {
        if (left < child.leaves) {
          next = child;
          break;
        }
        left -= child.leaves;
        before += child.weight;
      }
      if (next === undefined)
        throw new EmbeddedInvariantError("sequence: a view page short of its leaves");
      item = next;
    }
  }

  /** Leaves `from..to`, and the weight before them: one descent, then the pages that follow. */
  span(nodes: Nodes, from: number, to: number): readonly [number, Leaf[]] {
    const out: Leaf[] = [];
    if (from >= to) return [0, out];
    let [page, at, weight] = this.#pageAt(nodes, 0, from);
    let before: number | undefined;
    for (;;) {
      for (const item of page.items) {
        if (at >= from && at < to && item.node.kind === "leaf") {
          before ??= weight;
          out.push(item.node.leaf);
        }
        at += item.leaves;
        weight += item.weight;
      }
      if (at >= to || at >= this.leaves) break;
      const [next, start, held] = this.#pageAt(nodes, 0, at);
      if (start !== at)
        throw new EmbeddedInvariantError("sequence: view pages that do not tile their level");
      page = next;
      weight = held;
    }
    return [before ?? weight, out];
  }

  /**
   * The level-`level` page holding leaf `leaf` (the last page for the leaf past the end), the index
   * of its first leaf, and the weight before it.
   */
  #pageAt(nodes: Nodes, level: number, leaf: number): readonly [ViewPage, number, number] {
    const top = this.top;
    if (top?.node.kind !== "page")
      throw new EmbeddedInvariantError("sequence: a view with no page");
    let key = top.node.key;
    let start = 0;
    let weight = 0;
    for (;;) {
      const page = View.#page(nodes, key);
      if (key.position.level === level) return [page, start, weight];
      const items = page.items;
      let next: Item | undefined;
      for (let index = 0; index < items.length; index++) {
        const child = items[index];
        if (child === undefined) break;
        if (leaf < start + child.leaves || index + 1 === items.length) {
          next = child;
          break;
        }
        start += child.leaves;
        weight += child.weight;
      }
      if (next?.node.kind !== "page")
        throw new EmbeddedInvariantError("sequence: a view page level out of order");
      key = next.node.key;
    }
  }

  /** Replace leaves `from..to` by `leaves`, hashing what it writes when `hashes` is given. */
  replace(
    nodes: Nodes,
    from: number,
    to: number,
    leaves: readonly Leaf[],
    hashes: Hashes | undefined,
  ): void {
    const top = this.top;
    const old = top?.node.kind === "page" ? top.node.key.position.level : undefined;
    const total = this.leaves;
    let items: Item[] = leaves.map((leaf) => Item.leaf(leaf, hashes));
    let low = from;
    let high = to;
    for (let level = 0; ; level++) {
      const [region, start, end] =
        old !== undefined && level <= old
          ? this.#region(nodes, level, low, high, items)
          : [items, 0, total];
      const whole = start === 0 && end >= total;
      if (region.length === 0 && whole) {
        this.top = undefined;
        return;
      }
      const pages: Item[] = [];
      let open: Item[] = [];
      for (const item of region) {
        const closes = item.lvl > level;
        open.push(item);
        if (closes) {
          pages.push(this.#write(nodes, level, open, hashes));
          open = [];
        }
      }
      const closed = pages.length;
      if (open.length > 0) pages.push(this.#write(nodes, level, open, hashes));
      if (whole && closed === 0) {
        this.top = pages.pop();
        return;
      }
      items = pages;
      low = start;
      high = end;
    }
  }

  /**
   * The old level-`level` items over leaves `low..high` replaced by `items`, with every item of the
   * pages that held them and of the pages after them up to one that closes: the region to chunk
   * again, and the leaves its old pages covered.
   */
  #region(
    nodes: Nodes,
    level: number,
    low: number,
    high: number,
    items: readonly Item[],
  ): readonly [Item[], number, number] {
    const total = this.leaves;
    let [page, start] = this.#pageAt(nodes, level, low);
    const begin = start;
    const region: Item[] = [];
    let at = start;
    let placed = false;
    for (;;) {
      for (const item of page.items) {
        const end = at + item.leaves;
        if (!placed && at >= low) {
          region.push(...items);
          placed = true;
        }
        if (!(at >= low && end <= high && at < high)) region.push(item);
        at = end;
      }
      if (!placed && at >= low) {
        region.push(...items);
        placed = true;
      }
      const last = region.at(-1);
      const closes = last !== undefined && last.lvl > level;
      if (at >= total || (at >= high && closes)) break;
      [page, start] = this.#pageAt(nodes, level, at);
      if (start !== at)
        throw new EmbeddedInvariantError("sequence: view pages that do not tile their level");
    }
    return [region, begin, at];
  }

  #write(nodes: Nodes, level: number, written: readonly Item[], hashes: Hashes | undefined): Item {
    const items =
      hashes === undefined
        ? written
        : written.map((item) =>
            item.digest === undefined ? this.#fill(nodes, item, hashes) : item,
          );
    let digest: Uint8Array | undefined;
    if (hashes !== undefined) {
      hashes.pages += 1;
      const digests: Uint8Array[] = [];
      for (const item of items) if (item.digest !== undefined) digests.push(item.digest);
      digest = Digest.page(level, digests);
    }
    const lvl = items.at(-1)?.lvl ?? 0;
    let weight = 0;
    let leaves = 0;
    for (const item of items) {
      weight += item.weight;
      leaves += item.leaves;
    }
    const first = items[0];
    if (first === undefined) throw new EmbeddedInvariantError("sequence: an empty view page");
    const position = new Position("view", this.container, level, first.first);
    const key = nodes.write(new ViewPage(position, items));
    return new Item({ kind: "page", key }, digest, lvl, weight, leaves);
  }

  /** `item` with its digest, hashing the leaves and rewriting the pages under it that lack theirs. */
  #fill(nodes: Nodes, item: Item, hashes: Hashes): Item {
    if (item.digest !== undefined) return item;
    const node = item.node;
    if (node.kind === "leaf") return Item.leaf(node.leaf, hashes);
    const page = View.#page(nodes, node.key);
    return this.#write(nodes, node.key.position.level, page.items, hashes);
  }

  /** The tree digest, `tree(L)` of protocol §2.5, hashing whatever is not yet hashed. */
  digest(nodes: Nodes, hashes: Hashes): Uint8Array {
    const held = this.top;
    if (held === undefined) return Digest.tree(undefined);
    const top = this.#fill(nodes, held, hashes);
    const level = top.node.kind === "page" ? top.node.key.position.level : 0;
    this.top = top;
    return Digest.tree({ id: top.digest ?? new Uint8Array(32), level });
  }

  /** Every leaf in order: a whole-value read. */
  all(nodes: Nodes): Leaf[] {
    const out: Leaf[] = [];
    const stack: Item[] = this.top === undefined ? [] : [this.top];
    for (;;) {
      const item = stack.pop();
      if (item === undefined) return out;
      const node = item.node;
      if (node.kind === "leaf") out.push(node.leaf);
      else {
        const items = View.#page(nodes, node.key).items;
        for (let at = items.length - 1; at >= 0; at--) {
          const child = items[at];
          if (child !== undefined) stack.push(child);
        }
      }
    }
  }

  /** Every page of this version with its key, top first. */
  nodes(nodes: Nodes, out: (readonly [Key, Page])[]): void {
    const top = this.top;
    const stack: Key[] = top?.node.kind === "page" ? [top.node.key] : [];
    for (;;) {
      const key = stack.pop();
      if (key === undefined) return;
      const page = View.#page(nodes, key);
      for (const item of page.items) if (item.node.kind === "page") stack.push(item.node.key);
      out.push([key, page]);
    }
  }
}
