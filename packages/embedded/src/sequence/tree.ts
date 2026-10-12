/**
 * The walker's transient order (Eg-walker §3.3): every item a replay has placed, in document
 * order, as runs of items in leaves of a counted B+tree, with each item's left origin, right
 * parent (FugueMax), state at the replay's version (`cur`: not yet inserted, inserted, or deleted
 * some number of times) and whether it is deleted at the end (`end`). A run is items
 * `id..id + len` inserted together, each the left origin of the next, sharing one right parent and
 * one state. Nodes count their subtree's items, the items known at the current version, the items
 * inserted there, and the items visible at the end. `crates/sequence/src/tree.rs` is the same tree.
 */
import { Starts } from "./starts";

/** The id `NONE` stands for the start (as a left origin) or the end (as a right parent). */
export const NONE = 0xffff_ffff;
/** Ids from here up are placeholders: the content as it stood before the replay began. */
export const PLACEHOLDER = 0x8000_0000;
export const NOT_YET = -1;
export const INSERTED = 0;

const LEAF_SPANS = 64;
const NODE_CHILDREN = 32;
const NIL = -1;

export interface Span {
  id: number;
  len: number;
  /** The first item's left origin; each later item's is the item before it. */
  left: number;
  right: number;
  cur: number;
  end: boolean;
}

export const leftAt = (span: Span, at: number): number => (at === 0 ? span.left : span.id + at - 1);

function split(span: Span, at: number): Span {
  const tail = { ...span, id: span.id + at, len: span.len - at, left: span.id + at - 1 };
  span.len = at;
  return tail;
}

const continues = (span: Span, next: Span): boolean =>
  span.id + span.len === next.id &&
  next.left === span.id + span.len - 1 &&
  span.right === next.right &&
  span.cur === next.cur &&
  span.end === next.end;

interface Sum {
  items: number;
  known: number;
  cur: number;
  end: number;
}

const empty = (): Sum => ({ items: 0, known: 0, cur: 0, end: 0 });

function add(into: Sum, other: Sum): void {
  into.items += other.items;
  into.known += other.known;
  into.cur += other.cur;
  into.end += other.end;
}

const sumOf = (span: Span): Sum => ({
  items: span.len,
  known: span.cur === NOT_YET ? 0 : span.len,
  cur: span.cur === INSERTED ? span.len : 0,
  end: span.end ? 0 : span.len,
});

/** Which items a count or a position counts. */
export type Count = keyof Sum;

interface Leaf {
  spans: Span[];
  parent: number;
  next: number;
}

interface Node {
  children: number[];
  sums: Sum[];
  parent: number;
  leaves: boolean;
}

/**
 * Item `at` of span `span` of leaf `leaf`, or, as an insertion point, the place before it;
 * `span === spans.length` is the leaf's end.
 */
export interface At {
  readonly leaf: number;
  readonly span: number;
  readonly at: number;
}

export class Tree {
  readonly #leaves: Leaf[] = [{ spans: [], parent: 0, next: NIL }];
  readonly #nodes: Node[] = [{ children: [0], sums: [empty()], parent: NIL, leaves: true }];
  #root = 0;
  readonly #first = 0;
  /** Each span's first id, and the leaf holding it. */
  readonly #starts = new Starts();

  /** A tree holding only `len` placeholder items, inserted and visible. */
  static placeholder(len: number): Tree {
    const tree = new Tree();
    if (len > 0) {
      const span: Span = {
        id: PLACEHOLDER,
        len,
        left: NONE,
        right: NONE,
        cur: INSERTED,
        end: false,
      };
      (tree.#leaves[0] as Leaf).spans.push(span);
      tree.#index(PLACEHOLDER, 0);
      tree.#refresh(0);
    }
    return tree;
  }

  #index(id: number, leaf: number): void {
    this.#starts.set(id, leaf);
  }

  #total(node: number): Sum {
    const sum = empty();
    for (const child of (this.#nodes[node] as Node).sums) add(sum, child);
    return sum;
  }

  count(count: Count): number {
    return this.#total(this.#root)[count];
  }

  #refresh(leaf: number): void {
    const sum = empty();
    const held = this.#leaves[leaf] as Leaf;
    for (const span of held.spans) add(sum, sumOf(span));
    const node = this.#nodes[held.parent] as Node;
    node.sums[node.children.indexOf(leaf)] = sum;
    this.#lift(held.parent);
  }

  #lift(start: number): void {
    let node = start;
    for (;;) {
      const parent = (this.#nodes[node] as Node).parent;
      if (parent === NIL) return;
      const sum = this.#total(node);
      const held = this.#nodes[parent] as Node;
      held.sums[held.children.indexOf(node)] = sum;
      node = parent;
    }
  }

  span(at: At): Span {
    return (this.#leaves[at.leaf] as Leaf).spans[at.span] as Span;
  }

  start(): At {
    return { leaf: this.#first, span: 0, at: 0 };
  }

  /** The item at `at`, moving past a leaf's end; `undefined` past the last. */
  item(start: At): At | undefined {
    let at = start;
    for (;;) {
      const leaf = this.#leaves[at.leaf] as Leaf;
      if (at.span < leaf.spans.length) return at;
      if (leaf.next === NIL) return undefined;
      at = { leaf: leaf.next, span: 0, at: 0 };
    }
  }

  /** The place just after item `at`. */
  after(at: At): At {
    return at.at + 1 < this.span(at).len
      ? { ...at, at: at.at + 1 }
      : { ...at, span: at.span + 1, at: 0 };
  }

  /** The place just after span `at` ends. */
  past(at: At): At {
    return { ...at, span: at.span + 1, at: 0 };
  }

  /** The `index`th item `count` counts. */
  locate(count: Count, start: number): At | undefined {
    let index = start;
    let node = this.#root;
    for (;;) {
      const held = this.#nodes[node] as Node;
      let child: number | undefined;
      for (let at = 0; at < held.children.length; at++) {
        const here = (held.sums[at] as Sum)[count];
        if (index < here) {
          child = held.children[at];
          break;
        }
        index -= here;
      }
      if (child === undefined) return undefined;
      if (!held.leaves) {
        node = child;
        continue;
      }
      const spans = (this.#leaves[child] as Leaf).spans;
      for (let span = 0; span < spans.length; span++) {
        const here = sumOf(spans[span] as Span)[count];
        // A span's items share one state, so it counts all of them or none.
        if (index < here) return { leaf: child, span, at: index };
        index -= here;
      }
      return undefined;
    }
  }

  /** How many items `count` counts before `at`. */
  before(count: Count, at: At): number {
    const leaf = this.#leaves[at.leaf] as Leaf;
    let total = 0;
    const upto = Math.min(at.span, leaf.spans.length);
    for (let span = 0; span < upto; span++) total += sumOf(leaf.spans[span] as Span)[count];
    const span = leaf.spans[at.span];
    if (span !== undefined && sumOf(span)[count] > 0) total += at.at;
    let child = at.leaf;
    let node = leaf.parent;
    while (node !== NIL) {
      const held = this.#nodes[node] as Node;
      const before = held.children.indexOf(child);
      for (let sibling = 0; sibling < before; sibling++)
        total += (held.sums[sibling] as Sum)[count];
      child = node;
      node = held.parent;
    }
    return total;
  }

  /** The item `id`, when the tree holds it. */
  find(id: number): At | undefined {
    const leaf = this.#starts.floor(id);
    if (leaf === undefined) return undefined;
    const spans = (this.#leaves[leaf] as Leaf).spans;
    for (let span = 0; span < spans.length; span++) {
      const held = spans[span] as Span;
      if (held.id <= id && id < held.id + held.len) return { leaf, span, at: id - held.id };
    }
    return undefined;
  }

  /** Item `id`'s place among all items: `-1` for the start. */
  rank(id: number): number {
    const at = this.find(id);
    return at === undefined ? -1 : this.before("items", at);
  }

  /** Item `id`'s place among all items, the end for `NONE`. */
  rankRight(id: number): number {
    return id === NONE ? this.count("items") : this.rank(id);
  }

  /** Split the span at `at` before item `at.at`; answers the place of that item. */
  #cut(at: At): At {
    if (at.at === 0) return at;
    const leaf = this.#leaves[at.leaf] as Leaf;
    const tail = split(leaf.spans[at.span] as Span, at.at);
    leaf.spans.splice(at.span + 1, 0, tail);
    this.#index(tail.id, at.leaf);
    const moved = { ...at, span: at.span + 1, at: 0 };
    if (leaf.spans.length > LEAF_SPANS) return this.#splitLeaf(at.leaf, moved);
    return moved;
  }

  /**
   * Place `span` just before `at`, extending the span before it when it continues it; answers
   * where its first item landed.
   */
  insert(place: At, span: Span): At {
    const at = this.#cut(place);
    const leaf = this.#leaves[at.leaf] as Leaf;
    const before = leaf.spans[at.span - 1];
    if (at.span > 0 && before !== undefined && continues(before, span)) {
      before.len += span.len;
      this.#refresh(at.leaf);
      return { ...at, span: at.span - 1, at: before.len - span.len };
    }
    leaf.spans.splice(at.span, 0, { ...span });
    this.#index(span.id, at.leaf);
    if (leaf.spans.length > LEAF_SPANS) return this.#splitLeaf(at.leaf, at);
    this.#refresh(at.leaf);
    return at;
  }

  /** Change `len` items from `id` on with `change`, a span at a time. */
  modify(start: number, len: number, change: (span: Span) => void): void {
    let id = start;
    let left = len;
    while (left > 0) {
      const found = this.find(id);
      if (found === undefined) return;
      const at = this.#cut(found);
      if (left < this.span(at).len) this.#cut({ ...at, at: left });
      const place = this.find(id) ?? at;
      const span = this.span(place);
      const taken = span.len;
      change(span);
      this.#refresh(place.leaf);
      id += taken;
      left -= Math.min(taken, left);
    }
  }

  #splitLeaf(leaf: number, landed: At): At {
    const held = this.#leaves[leaf] as Leaf;
    const half = held.spans.length >> 1;
    const fresh = this.#leaves.length;
    const spans = held.spans.splice(half);
    const next = held.next;
    held.next = fresh;
    for (const span of spans) this.#index(span.id, fresh);
    this.#leaves.push({ spans, parent: held.parent, next });
    this.#adopt(held.parent, leaf, fresh);
    this.#refresh(leaf);
    this.#refresh(fresh);
    return landed.span >= half ? { ...landed, leaf: fresh, span: landed.span - half } : landed;
  }

  #adopt(node: number, child: number, fresh: number): void {
    const held = this.#nodes[node] as Node;
    const at = held.children.indexOf(child) + 1;
    held.children.splice(at, 0, fresh);
    held.sums.splice(at, 0, empty());
    if (held.children.length <= NODE_CHILDREN) return;
    const half = held.children.length >> 1;
    const children = held.children.splice(half);
    const sums = held.sums.splice(half);
    const split = this.#nodes.length;
    for (const moved of children) {
      if (held.leaves) (this.#leaves[moved] as Leaf).parent = split;
      else (this.#nodes[moved] as Node).parent = split;
    }
    this.#nodes.push({ children, sums, parent: held.parent, leaves: held.leaves });
    if (held.parent === NIL) {
      const root = this.#nodes.length;
      this.#nodes.push({
        children: [node, split],
        sums: [this.#total(node), this.#total(split)],
        parent: NIL,
        leaves: false,
      });
      held.parent = root;
      (this.#nodes[split] as Node).parent = root;
      this.#root = root;
    } else {
      this.#adopt(held.parent, node, split);
      this.#lift(node);
      this.#lift(split);
    }
  }

  /** Every span in document order. */
  *spans(): Generator<Span> {
    let leaf = this.#first;
    while (leaf !== NIL) {
      const held = this.#leaves[leaf] as Leaf;
      yield* held.spans;
      leaf = held.next;
    }
  }

  /** How many spans and leaves the tree holds. */
  size(): { readonly spans: number; readonly leaves: number } {
    let spans = 0;
    for (const leaf of this.#leaves) spans += leaf.spans.length;
    return { spans, leaves: this.#leaves.length };
  }
}
