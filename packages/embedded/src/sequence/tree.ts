/**
 * A counted B+tree of runs: the v2 order tree ({@link Positions}) is this tree over
 * its own run (`Kind`). Every item is in document order, as runs of items in leaves; nodes keep
 * each child's summary, so each position asked for is one descent, and runs are indexed by their
 * first key, so an item named by its key is one ordered lookup, a scan of one leaf and a walk up
 * the parents.
 *
 * A run is items `key..` placed together, each continuing the one before, sharing one state. A
 * node also keeps a tag pending over each child (the v2 order's lazy delete, retract and `named`
 * tags), so a range write tags the O(log n) nodes covering it and pushes a
 * tag down only along the paths it walks. Leaves and nodes are slots linked by handle to their
 * parent; each records whether it changed since its owner last wrote it out. A clone shares every
 * slot and the index with the tree it was cloned from, and a write copies only the slots it
 * changes while the other may still read them (`shared.rs`'s `Shared` layout).
 *
 * A slot can stand unloaded: its parent already holds its sum and tag, so every count is right
 * without it, and a read or write that steps into it throws `EmbeddedUnloadedError` with what its
 * owner gave to name it. Loading fills it and changes no answer; like a write it copies a slot a
 * clone shares first, since the children a node's load takes are this tree's slots alone.
 * `crates/sequence/src/tree.rs` is the same tree.
 */
import { EmbeddedUnloadedError } from "../lib/error";
import { Slots } from "./v2/slots";
import type { Positions } from "../../../../docs/spec/fields/conflicts.yaml";

const NODE_CHILDREN = 32;
const NIL = -1;

/** Each run's first key, and the leaf holding it. */

/**
 * Which end of its range a search answers from: the first run a test accepts, passing over one the
 * range enters in its middle (`starts`) or not (`first`), or the last.
 */
type Toward = "first" | "starts" | "last";
export interface Index<K> {
  /** The leaf filed under the last key at or before `key`. */
  floor(key: K): number | undefined;
  set(key: K, leaf: number): void;
  /** File every key of `key..=last` under `leaf`, and `key` itself. */
  refile(key: K, last: K, leaf: number): void;
  /** Forget every key of `key..=last`. */
  unfile(key: K, last: K): void;
  clone(): Index<K>;
}

/**
 * A run the tree holds (`U`), what a node knows of a subtree (`S`, sums every part of it adds
 * to), a tag pending over a subtree (`T`), and the key naming an item (`K`).
 */
export interface Kind<U, S, T, K> {
  /** Runs a leaf holds before it splits. */
  readonly cap: number;
  /** Whether its tags can be pending at all. */
  readonly tagged: boolean;
  key(unit: U): K;
  /** The key of its last item. */
  last(unit: U): K;
  len(unit: U): number;
  /** The offset of the item `key` names, when the run holds it. */
  offset(unit: U, key: K): number | undefined;
  /** The items from `at` on, as a run of their own; the run keeps those before. */
  split(unit: U, at: number): U;
  /** Whether `next`, right after `unit`, continues it as one run. */
  continues(unit: U, next: U): boolean;
  /** `next`, which continues `unit`, joined onto it. */
  absorb(unit: U, next: U): void;
  copy(unit: U): U;
  /** `into` made `unit`'s sum. */
  load(into: S, unit: U): void;
  /** `into` made equal to `from`. */
  assign(into: S, from: S): void;
  zero(): S;
  add(into: S, other: S): void;
  /** The items a sum counts. */
  items(sum: S): number;
  /** The empty tag. */
  none(): T;
  copyTag(tag: T): T;
  empty(tag: T): boolean;
  /** `outer` applied over `tag`: the two as one pending tag. */
  absorbTag(tag: T, outer: T): void;
  apply(tag: T, unit: U): void;
  /** `sum` made what it is once `tag` covers it. */
  cover(tag: T, sum: S): void;
  index(): Index<K>;
}

/** A slot's owner: the tree that may change it in place. */
type Owner = object;

class Leaf<U> {
  constructor(
    public units: U[],
    public parent: number,
    public dirty: boolean,
    readonly owner: Owner,
    /** What names it while it stands unloaded. */
    public need: object | undefined,
  ) {}
}

class Node<S, T> {
  constructor(
    public children: number[],
    /** Each child's sum, its own tag applied. */
    public sums: S[],
    public tags: T[],
    public parent: number,
    public leaves: boolean,
    public dirty: boolean,
    readonly owner: Owner,
    public need: object | undefined,
  ) {}
}

/**
 * Item `item` of run `span` of leaf `leaf`, or, as an insertion point, the place before it;
 * `span === units.length` is the leaf's end.
 */
export interface At {
  readonly leaf: number;
  readonly span: number;
  readonly item: number;
}

/** A slot of the tree: a leaf or a node. */
export interface Slot {
  readonly leaf: boolean;
  readonly handle: number;
}

const leafSlot = (handle: number): Slot => ({ leaf: true, handle });
const nodeSlot = (handle: number): Slot => ({ leaf: false, handle });

/**
 * A position a descent or a walk up found, the tree's own and good until its next read: the item,
 * the sum of everything before its run with every tag over it applied, and the tags over its leaf
 * (good until the next write).
 */
export interface Found<S, T> extends At {
  readonly before: S;
  readonly tag: T;
}

/** The one `Found` a tree answers with, refilled by each read. */
interface Cursor<S, T> {
  leaf: number;
  span: number;
  item: number;
  readonly before: S;
  tag: T;
}

/** A node as its owner reads it: its children (leaves when `leaves`), their sums and their tags. */
export interface Branch<S, T> {
  readonly children: readonly number[];
  readonly sums: readonly S[];
  readonly tags: readonly T[];
  readonly leaves: boolean;
}

/** What a range write does to every run it covers. */
export type Write<U, T> =
  /** Leave a tag over the range: on the covering nodes, materialized only at its ends. */
  | { readonly kind: "tag"; readonly tag: T }
  /** Change every run of the range, its ends split off. */
  | { readonly kind: "change"; readonly change: (unit: U) => void }
  | { readonly kind: "remove" };

export class Tree<U, S, T, K> {
  #leaves = new Slots<Leaf<U>>();
  #nodes = new Slots<Node<S, T>>();
  /** What the slots this tree may change in place carry. */
  #owner: Owner = {};
  #root = 0;
  #height = 2;
  /** The tag pending over the whole tree. */
  #tag: T;
  #index: Index<K>;
  #freeLeaves: number[] = [];
  #freeNodes: number[] = [];
  /** Slots emptied since their owner last took them, which no new slot takes before then. */
  #freed: Slot[] = [];
  #steps = 0;
  /** A sum a read fills and drops before it returns. */
  readonly #scratch: S;
  /** The sum a descent or a walk up answers as `before`. */
  readonly #before: S;
  /** What a descent or a walk up answers. */
  readonly #found: Cursor<S, T>;
  /** The empty tag, never changed: what a read answers over a leaf no tag covers. */
  readonly #none: T;
  /** The empty sum, never changed. */
  readonly #zero: S;
  /** The sum `total` answers. */
  readonly #total: S;
  /**
   * Leaves a range write emptied, grew past their cap and left under a quarter of it, and nodes it
   * left a child short.
   */
  readonly #emptied: number[] = [];
  readonly #grown: number[] = [];
  readonly #thin: number[] = [];
  readonly #short: number[] = [];

  constructor(protected readonly kind: Kind<U, S, T, K>) {
    this.#scratch = kind.zero();
    this.#before = kind.zero();
    this.#found = { leaf: 0, span: 0, item: 0, before: this.#before, tag: kind.none() };
    this.#zero = kind.zero();
    this.#total = kind.zero();
    this.#none = kind.none();
    this.#leaves.push(new Leaf<U>([], 0, true, this.#owner, undefined));
    this.#nodes.push(
      new Node([0], [kind.zero()], [kind.none()], NIL, true, true, this.#owner, undefined),
    );
    this.#tag = kind.none();
    this.#index = kind.index();
  }

  /**
   * A tree whose root node stands unloaded, named by `need`, with `tag` pending over it and
   * `height` levels, its leaves one.
   */
  static unloaded<U, S, T, K>(
    kind: Kind<U, S, T, K>,
    need: object,
    tag: T,
    height: number,
  ): Tree<U, S, T, K> {
    const tree = new Tree(kind);
    tree.#leaves = new Slots();
    tree.#nodes = new Slots();
    tree.#nodes.push(new Node([], [], [], NIL, height === 2, false, tree.#owner, need));
    tree.#tag = tag;
    tree.#height = height;
    return tree;
  }

  /**
   * The same tree, sharing every slot and the index with this one: neither changes a slot in place
   * again until it has copied it.
   */
  clone(): Tree<U, S, T, K> {
    const out = new Tree(this.kind);
    out.#leaves = this.#leaves.clone();
    out.#nodes = this.#nodes.clone();
    this.#owner = {};
    out.#root = this.#root;
    out.#height = this.#height;
    out.#tag = this.kind.copyTag(this.#tag);
    out.#index = this.#index.clone();
    out.#freeLeaves = [...this.#freeLeaves];
    out.#freeNodes = [...this.#freeNodes];
    out.#freed = [...this.#freed];
    out.#steps = this.#steps;
    return out;
  }

  /** Whether a slot holds its content. */
  loaded(slot: Slot): boolean {
    return (
      (slot.leaf ? this.#leaves.peek(slot.handle) : this.#nodes.peek(slot.handle))?.need ===
      undefined
    );
  }

  /** Fill unloaded leaf `leaf` with its runs, filing each. Nothing it answers changes. */
  fill(leaf: number, units: U[]): void {
    const held = this.#leaves.get(leaf);
    if (held.need === undefined) return;
    this.#leaves.set(leaf, new Leaf(units, held.parent, held.dirty, this.#owner, undefined));
    for (const unit of units) this.#index.set(this.kind.key(unit), leaf);
  }

  /**
   * Fill unloaded node `node` with its children's sums and tags (leaves when `leaves`): each child
   * an unloaded slot named by its `needs` entry. Answers the children's handles.
   */
  fillNode(
    node: number,
    sums: S[],
    tags: T[],
    leaves: boolean,
    needs: readonly object[],
  ): number[] {
    const held = this.#nodes.get(node);
    if (held.need === undefined) return held.children;
    const children = needs.map((need) =>
      leaves
        ? this.#allocLeaf(new Leaf<U>([], node, false, this.#owner, need))
        : this.#allocNode(new Node<S, T>([], [], [], node, false, false, this.#owner, need)),
    );
    this.#nodes.set(
      node,
      new Node(children, sums, tags, held.parent, leaves, held.dirty, this.#owner, undefined),
    );
    return children;
  }

  /** Leaf `leaf`, loaded. */
  #leaf(leaf: number): Leaf<U> {
    const held = this.#leaves.get(leaf);
    if (held.need !== undefined) throw new EmbeddedUnloadedError(held.need);
    return held;
  }

  /** Node `node`, loaded. */
  #node(node: number): Node<S, T> {
    const held = this.#nodes.get(node);
    if (held.need !== undefined) throw new EmbeddedUnloadedError(held.need);
    return held;
  }

  /** Leaf `leaf` to change: copied first when a clone may still read it. */
  #leafMut(leaf: number): Leaf<U> {
    const held = this.#leaf(leaf);
    if (held.owner === this.#owner) return held;
    const kind = this.kind;
    const own = new Leaf(
      held.units.map((unit) => kind.copy(unit)),
      held.parent,
      held.dirty,
      this.#owner,
      undefined,
    );
    this.#leaves.set(leaf, own);
    return own;
  }

  /** Node `node` to change: copied first when a clone may still read it. */
  #nodeMut(node: number): Node<S, T> {
    const held = this.#node(node);
    if (held.owner === this.#owner) return held;
    const kind = this.kind;
    const own = new Node(
      [...held.children],
      held.sums.map((sum) => this.#copy(sum)),
      held.tags.map((tag) => kind.copyTag(tag)),
      held.parent,
      held.leaves,
      held.dirty,
      this.#owner,
      undefined,
    );
    this.#nodes.set(node, own);
    return own;
  }

  /** A sum of its own, equal to `sum`. */
  #copy(sum: S): S {
    const out = this.kind.zero();
    this.kind.assign(out, sum);
    return out;
  }

  /** Leaf `leaf`'s runs, to change in place. */
  protected unitsOf(leaf: number): U[] {
    return this.#leafMut(leaf).units;
  }

  /** File `key` under `leaf`. */
  protected fileUnder(key: K, leaf: number): void {
    this.#index.set(key, leaf);
  }

  /** The run at `at`, to change in place. */
  protected unitMut(at: At): U {
    return this.#leafMut(at.leaf).units[at.span] as U;
  }

  /** Nodes and leaves descents and walks have stepped onto so far. */
  get steps(): number {
    return this.#steps;
  }

  /** `into` made the sum of node `node`'s children. */
  #sumInto(into: S, node: number): void {
    const kind = this.kind;
    kind.assign(into, this.#zero);
    const sums = this.#node(node).sums;
    for (let at = 0; at < sums.length; at++) kind.add(into, sums[at] as S);
  }

  /** `into` made the sum of leaf `leaf`'s runs. */
  #leafInto(into: S, leaf: number): void {
    const kind = this.kind;
    kind.assign(into, this.#zero);
    const scratch = this.#scratch;
    const units = this.#leaf(leaf).units;
    for (let at = 0; at < units.length; at++) {
      kind.load(scratch, units[at] as U);
      kind.add(into, scratch);
    }
  }

  /**
   * `own`, a child's tag, applied under `outer`, the tags over its parent: one of them when the
   * other is empty, so a read that only reads them allocates nothing.
   */
  #within(own: T, outer: T): T {
    const kind = this.kind;
    if (kind.empty(own)) return outer;
    if (kind.empty(outer)) return own;
    const inner = kind.copyTag(own);
    kind.absorbTag(inner, outer);
    return inner;
  }

  /** `sum` with `tag` over it, in the scratch sum when the tag covers anything. */
  #seen(tag: T, sum: S): S {
    const kind = this.kind;
    if (kind.empty(tag)) return sum;
    const scratch = this.#scratch;
    kind.assign(scratch, sum);
    kind.cover(tag, scratch);
    return scratch;
  }

  /** `unit`'s sum with `tag` over it, in the scratch sum. */
  #unit(tag: T, unit: U, bare: boolean): S {
    const kind = this.kind;
    const scratch = this.#scratch;
    kind.load(scratch, unit);
    if (!bare) kind.cover(tag, scratch);
    return scratch;
  }

  /** The whole tree's sum: the tree's own, good until its next read. */
  total(): S {
    const sum = this.#total;
    this.#sumInto(sum, this.#root);
    if (!this.kind.empty(this.#tag)) this.kind.cover(this.#tag, sum);
    return sum;
  }

  /** The tree's height in levels, its leaves one. */
  height(): number {
    return this.#height;
  }

  /** Child `child`'s sum in node `held`, at `at`, made `sum` with its tag over it. */
  #entry(held: Node<S, T>, at: number, sum: S): void {
    const into = held.sums[at] as S;
    this.kind.assign(into, sum);
    const tag = held.tags[at] as T;
    if (!this.kind.empty(tag)) this.kind.cover(tag, into);
  }

  /** Recompute `leaf`'s entry in its parent, and every sum above it. */
  protected refresh(leaf: number): void {
    const held = this.#leafMut(leaf);
    held.dirty = true;
    const node = this.#nodeMut(held.parent);
    const sum = this.#before;
    this.#leafInto(sum, leaf);
    this.#entry(node, node.children.indexOf(leaf), sum);
    node.dirty = true;
    this.#lift(held.parent);
  }

  #lift(start: number): void {
    let node = start;
    const sum = this.#before;
    for (;;) {
      const parent = this.#node(node).parent;
      if (parent === NIL) return;
      const held = this.#nodeMut(parent);
      this.#sumInto(sum, node);
      this.#entry(held, held.children.indexOf(node), sum);
      held.dirty = true;
      node = parent;
    }
  }

  /** Add `gained`, what `leaf` gained, to every sum above it. */
  #bump(leaf: number, gained: S): void {
    const kind = this.kind;
    this.#leafMut(leaf).dirty = true;
    let child = leaf;
    let node = this.#leaf(leaf).parent;
    while (node !== NIL) {
      const held = this.#nodeMut(node);
      const at = held.children.indexOf(child);
      const tag = held.tags[at] as T;
      if (!kind.empty(tag)) kind.cover(tag, gained);
      kind.add(held.sums[at] as S, gained);
      held.dirty = true;
      child = node;
      node = held.parent;
    }
  }

  span(at: At): U {
    return this.#leaf(at.leaf).units[at.span] as U;
  }

  /** The leftmost leaf under node `node`. */
  #first(node: number): number {
    let held = this.#node(node);
    for (;;) {
      const child = held.children[0] as number;
      if (held.leaves) return child;
      held = this.#node(child);
    }
  }

  start(): At {
    return { leaf: this.#first(this.#root), span: 0, item: 0 };
  }

  /** The leaf after `leaf` in order, when there is one. */
  #next(leaf: number): number | undefined {
    let child = leaf;
    let node = this.#leaf(leaf).parent;
    while (node !== NIL) {
      const held = this.#node(node);
      const at = held.children.indexOf(child) + 1;
      if (at < held.children.length) {
        const next = held.children[at] as number;
        return held.leaves ? next : this.#first(next);
      }
      child = node;
      node = held.parent;
    }
    return undefined;
  }

  /** The item at `at`, moving past a leaf's end; `undefined` past the last. */
  item(start: At): At | undefined {
    let at = start;
    for (;;) {
      if (at.span < this.#leaf(at.leaf).units.length) return at;
      const next = this.#next(at.leaf);
      if (next === undefined) return undefined;
      at = { leaf: next, span: 0, item: 0 };
    }
  }

  /** The place just after item `at`. */
  after(at: At): At {
    return at.item + 1 < this.kind.len(this.span(at))
      ? { leaf: at.leaf, span: at.span, item: at.item + 1 }
      : { leaf: at.leaf, span: at.span + 1, item: 0 };
  }

  /** The place just after span `at` ends. */
  past(at: At): At {
    return { leaf: at.leaf, span: at.span + 1, item: 0 };
  }

  /**
   * The `index`th item `measure` counts, with every tag over it applied: the sum before its run
   * and the tags over its leaf.
   */
  seek(measure: (sum: S) => number, start: number): Found<S, T> | undefined {
    const kind = this.kind;
    let index = start;
    let node = this.#root;
    let tag = this.#tag;
    const before = this.#before;
    kind.assign(before, this.#zero);
    for (;;) {
      this.#steps += 1;
      const held = this.#node(node);
      const sums = held.sums;
      let at = 0;
      for (; at < sums.length; at++) {
        const seen = this.#seen(tag, sums[at] as S);
        const here = measure(seen);
        if (index < here) break;
        index -= here;
        kind.add(before, seen);
      }
      if (at === sums.length) return undefined;
      const child = held.children[at] as number;
      tag = this.#within(held.tags[at] as T, tag);
      if (!held.leaves) {
        node = child;
        continue;
      }
      this.#steps += 1;
      const bare = kind.empty(tag);
      const units = this.#leaf(child).units;
      for (let span = 0; span < units.length; span++) {
        const seen = this.#unit(tag, units[span] as U, bare);
        const here = measure(seen);
        // A run's items share one state, so it counts all of them or none.
        if (index < here) return this.#at(child, span, index, tag);
        index -= here;
        kind.add(before, seen);
      }
      return undefined;
    }
  }

  /**
   * The sum of everything before run `at.span` of its leaf, every tag over it applied, and the tags
   * over its leaf: one walk up the parents.
   */
  prefix(at: At): Found<S, T> {
    const kind = this.kind;
    this.#steps += 1;
    const leaf = this.#leaf(at.leaf);
    const sum = this.#before;
    kind.assign(sum, this.#zero);
    const upto = Math.min(at.span, leaf.units.length);
    for (let span = 0; span < upto; span++)
      kind.add(sum, this.#unit(this.#tag, leaf.units[span] as U, true));
    let tag: T | undefined;
    let child = at.leaf;
    let node = leaf.parent;
    while (node !== NIL) {
      this.#steps += 1;
      const held = this.#node(node);
      const index = held.children.indexOf(child);
      const own = held.tags[index] as T;
      if (!kind.empty(own)) {
        kind.cover(own, sum);
        if (tag === undefined) tag = kind.copyTag(own);
        else kind.absorbTag(tag, own);
      }
      for (let prior = 0; prior < index; prior++) kind.add(sum, held.sums[prior] as S);
      child = node;
      node = held.parent;
    }
    if (!kind.empty(this.#tag)) {
      if (tag === undefined) tag = kind.copyTag(this.#tag);
      else kind.absorbTag(tag, this.#tag);
      kind.cover(this.#tag, sum);
    }
    return this.#at(at.leaf, at.span, at.item, tag ?? this.#none);
  }

  #at(leaf: number, span: number, item: number, tag: T): Found<S, T> {
    const found = this.#found;
    found.leaf = leaf;
    found.span = span;
    found.item = item;
    found.tag = tag;
    return found;
  }

  /** The item `key`, when a leaf the tree holds loaded holds it. */
  find(key: K): At | undefined {
    const leaf = this.#index.floor(key);
    if (leaf === undefined) return undefined;
    const held = this.#leaves.peek(leaf);
    if (held === undefined || held.need !== undefined) return undefined;
    const kind = this.kind;
    const units = held.units;
    for (let span = 0; span < units.length; span++) {
      const item = kind.offset(units[span] as U, key);
      if (item !== undefined) return { leaf, span, item };
    }
    return undefined;
  }

  /**
   * Split the run at `at` before item `at.item`, without splitting the leaf; answers the place of
   * that item.
   */
  #cutIn(at: At): At {
    if (at.item === 0) return at;
    const leaf = this.#leafMut(at.leaf);
    // The tail needs no entry of its own: the run before it, in the same leaf, holds the nearest
    // entry below its keys until a split moves it (`refile`) or a removal takes the head
    // (`change`).
    const tail = this.kind.split(leaf.units[at.span] as U, at.item);
    leaf.units.splice(at.span + 1, 0, tail);
    leaf.dirty = true;
    return { leaf: at.leaf, span: at.span + 1, item: 0 };
  }

  /** Split the run at `at` before item `at.item`; answers the place of that item. */
  protected cut(place: At): At {
    const at = this.#cutIn(place);
    if (this.#leaf(at.leaf).units.length > this.kind.cap) return this.#splitLeaf(at.leaf, at);
    return at;
  }

  /**
   * Push every tag pending over `leaf` down into it, top first, so its runs are as they read and
   * no entry on its path tags it.
   */
  #unfold(leaf: number): void {
    if (this.#bare(leaf)) return;
    const kind = this.kind;
    const path: number[] = [];
    let node = this.#leaf(leaf).parent;
    while (node !== NIL) {
      path.push(node);
      node = this.#node(node).parent;
    }
    if (!kind.empty(this.#tag)) {
      const tag = this.#tag;
      this.#tag = kind.none();
      this.#push(nodeSlot(this.#root), tag);
    }
    for (let depth = path.length - 1; depth >= 0; depth--) {
      const child = depth === 0 ? leafSlot(leaf) : nodeSlot(path[depth - 1] as number);
      const read = this.#node(path[depth] as number);
      if (kind.empty(read.tags[read.children.indexOf(child.handle)] as T)) continue;
      const held = this.#nodeMut(path[depth] as number);
      const at = held.children.indexOf(child.handle);
      const tag = held.tags[at] as T;
      held.tags[at] = kind.none();
      held.dirty = true;
      this.#push(child, tag);
    }
  }

  /** Whether no tag is pending over `leaf`. */
  #bare(leaf: number): boolean {
    const kind = this.kind;
    if (!kind.tagged) return true;
    if (!kind.empty(this.#tag)) return false;
    let child = leaf;
    let node = this.#leaf(leaf).parent;
    while (node !== NIL) {
      const held = this.#node(node);
      if (!kind.empty(held.tags[held.children.indexOf(child)] as T)) return false;
      child = node;
      node = held.parent;
    }
    return true;
  }

  /** Push `tag` one level down into a slot's children or runs. */
  #push(slot: Slot, tag: T): void {
    const kind = this.kind;
    if (kind.empty(tag)) return;
    if (slot.leaf) {
      const held = this.#leafMut(slot.handle);
      const units = held.units;
      for (const unit of units) kind.apply(tag, unit);
      held.dirty = true;
      // A leaf never holds two neighbours that continue each other; a tag can make them so.
      let index = 0;
      while (index + 1 < units.length) {
        if (kind.continues(units[index] as U, units[index + 1] as U)) {
          const [next] = units.splice(index + 1, 1);
          kind.absorb(units[index] as U, next as U);
        } else index += 1;
      }
      return;
    }
    const held = this.#nodeMut(slot.handle);
    for (let at = 0; at < held.tags.length; at++) {
      kind.absorbTag(held.tags[at] as T, tag);
      kind.cover(tag, held.sums[at] as S);
    }
    held.dirty = true;
  }

  /**
   * Place `unit` just before `place`, joined onto the run before it when it continues that run and
   * with the run after it when that continues it; answers where its first item landed.
   */
  insert(place: At, unit: U): At {
    const kind = this.kind;
    let at = place;
    if (!this.#bare(at.leaf)) {
      // Pushing tags down may join runs of the leaf: the place is kept by its item.
      let item = at.item;
      const units = this.#leaf(at.leaf).units;
      for (let span = 0; span < at.span; span++) item += kind.len(units[span] as U);
      this.#unfold(at.leaf);
      at = this.#placeOf(at.leaf, item);
    }
    at = this.cut(at);
    const delta = this.#before;
    kind.load(delta, unit);
    const index = at.span;
    const units = this.#leafMut(at.leaf).units;
    let landed: At;
    let into: number;
    const before = units[index - 1];
    if (index > 0 && before !== undefined && kind.continues(before, unit)) {
      const item = kind.len(before);
      kind.absorb(before, unit);
      landed = { leaf: at.leaf, span: at.span - 1, item };
      into = index - 1;
    } else {
      units.splice(index, 0, unit);
      this.#index.set(kind.key(unit), at.leaf);
      landed = at;
      into = index;
    }
    const next = units[into + 1];
    if (next !== undefined && kind.continues(units[into] as U, next)) {
      units.splice(into + 1, 1);
      kind.absorb(units[into] as U, next);
    }
    if (units.length > kind.cap) return this.#splitLeaf(at.leaf, landed);
    this.#bump(at.leaf, delta);
    return landed;
  }

  #allocLeaf(leaf: Leaf<U>): number {
    const handle = this.#freeLeaves.pop();
    if (handle !== undefined) {
      this.#leaves.set(handle, leaf);
      return handle;
    }
    return this.#leaves.push(leaf);
  }

  #allocNode(node: Node<S, T>): number {
    const handle = this.#freeNodes.pop();
    if (handle !== undefined) {
      this.#nodes.set(handle, node);
      return handle;
    }
    return this.#nodes.push(node);
  }

  #splitLeaf(leaf: number, landed: At): At {
    const held = this.#leafMut(leaf);
    const half = held.units.length >> 1;
    const units = held.units.splice(half);
    const parent = held.parent;
    held.dirty = true;
    const fresh = this.#allocLeaf(new Leaf(units, parent, true, this.#owner, undefined));
    const kind = this.kind;
    for (const unit of units) this.#index.refile(kind.key(unit), kind.last(unit), fresh);
    this.#adopt(parent, leaf, fresh);
    this.refresh(leaf);
    this.refresh(fresh);
    return landed.span >= half
      ? { leaf: fresh, span: landed.span - half, item: landed.item }
      : landed;
  }

  #adopt(node: number, child: number, fresh: number): void {
    const kind = this.kind;
    const held = this.#nodeMut(node);
    const at = held.children.indexOf(child) + 1;
    const tag = kind.copyTag(held.tags[at - 1] as T);
    held.children.splice(at, 0, fresh);
    held.sums.splice(at, 0, kind.zero());
    held.tags.splice(at, 0, tag);
    held.dirty = true;
    if (held.children.length <= NODE_CHILDREN) return;
    const half = held.children.length >> 1;
    const children = held.children.splice(half);
    const sums = held.sums.splice(half);
    const tags = held.tags.splice(half);
    const leaves = held.leaves;
    const parent = held.parent;
    const split = this.#allocNode(
      new Node(children, sums, tags, parent, leaves, true, this.#owner, undefined),
    );
    for (const moved of children) {
      const slot = leaves ? this.#leafMut(moved) : this.#nodeMut(moved);
      slot.parent = split;
      slot.dirty = true;
    }
    if (parent === NIL) {
      const left = kind.zero();
      const right = kind.zero();
      this.#sumInto(left, node);
      this.#sumInto(right, split);
      const root = this.#allocNode(
        new Node(
          [node, split],
          [left, right],
          [kind.none(), kind.none()],
          NIL,
          false,
          true,
          this.#owner,
          undefined,
        ),
      );
      this.#nodeMut(node).parent = root;
      this.#nodeMut(split).parent = root;
      this.#root = root;
      this.#height += 1;
    } else {
      this.#adopt(parent, node, split);
      this.#lift(node);
      this.#lift(split);
    }
  }

  /** Every run in document order, every tag over it applied. */
  runs(): U[] {
    const out: U[] = [];
    this.#gather(nodeSlot(this.#root), this.#tag, out);
    return out;
  }

  #gather(slot: Slot, tag: T, out: U[]): void {
    const kind = this.kind;
    if (slot.leaf) {
      for (const unit of this.#leaf(slot.handle).units) {
        const copy = kind.copy(unit);
        kind.apply(tag, copy);
        out.push(copy);
      }
      return;
    }
    const held = this.#node(slot.handle);
    for (let at = 0; at < held.children.length; at++) {
      const inner = this.#within(held.tags[at] as T, tag);
      const child = held.children[at] as number;
      this.#gather(held.leaves ? leafSlot(child) : nodeSlot(child), inner, out);
    }
  }

  /**
   * The first position in `from..to` whose run `hit` accepts (every tag over it applied),
   * descending only into subtrees whose sum `test` accepts. With `starts`, a run the range enters
   * in its middle is passed over.
   */
  search(
    from: number,
    upto: number,
    test: (sum: S) => boolean,
    hit: (unit: U) => boolean,
    starts: boolean,
  ): number | undefined {
    return this.#searched(from, upto, test, hit, starts ? "starts" : "first");
  }

  /** The end, within `from..to`, of the last run there `hit` accepts: `search` from the other end. */
  searchLast(
    from: number,
    upto: number,
    test: (sum: S) => boolean,
    hit: (unit: U) => boolean,
  ): number | undefined {
    return this.#searched(from, upto, test, hit, "last");
  }

  #searched(
    from: number,
    upto: number,
    test: (sum: S) => boolean,
    hit: (unit: U) => boolean,
    toward: Toward,
  ): number | undefined {
    const total = this.total();
    const to = Math.min(upto, this.kind.items(total));
    if (from >= to || !test(total)) return undefined;
    return this.#scan(nodeSlot(this.#root), this.#tag, 0, from, to, test, hit, toward);
  }

  #scan(
    slot: Slot,
    tag: T,
    start: number,
    from: number,
    to: number,
    test: (sum: S) => boolean,
    hit: (unit: U) => boolean,
    toward: Toward,
  ): number | undefined {
    const kind = this.kind;
    this.#steps += 1;
    const last = toward === "last";
    if (!slot.leaf) {
      const held = this.#node(slot.handle);
      const count = held.children.length;
      let at = start;
      if (last) for (const sum of held.sums) at += kind.items(sum);
      for (let step = 0; step < count; step++) {
        const index = last ? count - 1 - step : step;
        const sum = held.sums[index] as S;
        const low = last ? at - kind.items(sum) : at;
        const high = last ? at : at + kind.items(sum);
        if (high > from && low < to && test(this.#seen(tag, sum))) {
          const inner = this.#within(held.tags[index] as T, tag);
          const child = held.children[index] as number;
          const found = this.#scan(
            held.leaves ? leafSlot(child) : nodeSlot(child),
            inner,
            low,
            from,
            to,
            test,
            hit,
            toward,
          );
          if (found !== undefined) return found;
        }
        at = last ? low : high;
        if (last ? at <= from : at >= to) break;
      }
      return undefined;
    }
    const empty = kind.empty(tag);
    const units = this.#leaf(slot.handle).units;
    const count = units.length;
    let at = start;
    if (last) for (const unit of units) at += kind.len(unit);
    for (let step = 0; step < count; step++) {
      const unit = units[last ? count - 1 - step : step];
      if (unit === undefined) break;
      const low = last ? at - kind.len(unit) : at;
      const high = last ? at : at + kind.len(unit);
      if (high > from && low < to && !(toward === "starts" && low < from)) {
        let found: boolean;
        if (empty) found = hit(unit);
        else {
          const copy = kind.copy(unit);
          kind.apply(tag, copy);
          found = hit(copy);
        }
        if (found) return last ? Math.min(high, to) : Math.max(low, from);
      }
      at = last ? low : high;
      if (last ? at <= from : at >= to) break;
    }
    return undefined;
  }

  /** Apply `write` to the items at positions `from..to`. */
  write(from: number, to: number, write: Write<U, T>): void {
    const kind = this.kind;
    const sum = this.#before;
    this.#sumInto(sum, this.#root);
    const total = kind.items(sum);
    if (write.kind === "tag" && from === 0 && to >= total) {
      kind.absorbTag(this.#tag, write.tag);
      return;
    }
    if (from >= to) return;
    if (!kind.empty(this.#tag)) {
      const tag = this.#tag;
      this.#tag = kind.none();
      this.#push(nodeSlot(this.#root), tag);
    }
    const grown = this.#grown;
    const emptied = this.#emptied;
    const thin = this.#thin;
    const short = this.#short;
    this.#visit(this.#root, from, to, write);
    for (const leaf of emptied) {
      const node = this.#dropLeaf(leaf);
      if (node !== undefined) short.push(node);
    }
    for (const leaf of grown)
      if (this.#leaf(leaf).units.length > kind.cap)
        this.#splitLeaf(leaf, { leaf, span: 0, item: 0 });
    for (const leaf of thin) {
      const node = this.#mend(leaf);
      if (node !== undefined) short.push(node);
    }
    for (const node of short) this.#mendNode(node);
    grown.length = 0;
    emptied.length = 0;
    thin.length = 0;
    short.length = 0;
    this.#shrink();
  }

  /**
   * Join `leaf`, left with under a quarter of its cap, to a sibling of its parent's when the two
   * hold at most half of it: its next sibling first, else its previous. A leaf the pass already
   * joined to another is skipped. Answers the parent that lost a child.
   */
  #mend(leaf: number): number | undefined {
    const cap = this.kind.cap;
    const held = this.#leaf(leaf);
    if (held.parent === NIL || held.units.length >= cap >> 2) return undefined;
    const node = held.parent;
    const children = this.#node(node).children;
    const at = children.indexOf(leaf);
    const fits = (a: number, b: number) =>
      this.#leaf(a).units.length + this.#leaf(b).units.length <= cap >> 1;
    let left: number;
    if (at + 1 < children.length && fits(leaf, children[at + 1] as number)) left = at;
    else if (at > 0 && fits(children[at - 1] as number, leaf)) left = at - 1;
    else return undefined;
    this.#join(node, left);
    return node;
  }

  /**
   * Move the runs of `node`'s child `at + 1` onto its child `at`, both leaves, with the tags
   * pending over each pushed into it, and free the emptied leaf.
   */
  #join(node: number, at: number): void {
    const kind = this.kind;
    const read = this.#node(node);
    const left = read.children[at] as number;
    const right = read.children[at + 1] as number;
    for (const [index, leaf] of [
      [at, left],
      [at + 1, right],
    ] as const) {
      const held = this.#nodeMut(node);
      const tag = held.tags[index] as T;
      if (kind.empty(tag)) continue;
      held.tags[index] = kind.none();
      this.#push(leafSlot(leaf), tag);
    }
    const gone = this.#leafMut(right);
    const units = gone.units;
    gone.units = [];
    gone.parent = NIL;
    for (const unit of units) this.#index.refile(kind.key(unit), kind.last(unit), left);
    const held = this.#leafMut(left);
    const seam = held.units.length;
    for (const unit of units) held.units.push(unit);
    const before = held.units[seam - 1];
    const after = held.units[seam];
    if (before !== undefined && after !== undefined && kind.continues(before, after)) {
      held.units.splice(seam, 1);
      kind.absorb(before, after);
    }
    const parent = this.#nodeMut(node);
    parent.children.splice(at + 1, 1);
    parent.sums.splice(at + 1, 1);
    parent.tags.splice(at + 1, 1);
    this.#freed.push(leafSlot(right));
    this.refresh(left);
  }

  /**
   * `#mend` for `node` and each node above it a join leaves under a quarter of its children:
   * joined to a sibling node when the two name at most half of them. A node a join or a drop
   * emptied, and the root, are left.
   */
  #mendNode(start: number): void {
    let node = start;
    for (;;) {
      const held = this.#node(node);
      if (
        node === this.#root ||
        held.children.length === 0 ||
        held.children.length >= NODE_CHILDREN >> 2
      )
        return;
      const parent = held.parent;
      const siblings = this.#node(parent).children;
      const at = siblings.indexOf(node);
      const fits = (a: number, b: number) =>
        this.#node(a).children.length + this.#node(b).children.length <= NODE_CHILDREN >> 1;
      let left: number;
      if (at + 1 < siblings.length && fits(node, siblings[at + 1] as number)) left = at;
      else if (at > 0 && fits(siblings[at - 1] as number, node)) left = at - 1;
      else return;
      this.#adjoin(parent, left);
      node = parent;
    }
  }

  /**
   * Move the children of `node`'s child node `at + 1` onto its child node `at`, with the tags
   * pending over each pushed into it, and free the emptied node.
   */
  #adjoin(node: number, at: number): void {
    const kind = this.kind;
    const read = this.#node(node);
    const left = read.children[at] as number;
    const right = read.children[at + 1] as number;
    for (const [index, child] of [
      [at, left],
      [at + 1, right],
    ] as const) {
      const held = this.#nodeMut(node);
      const tag = held.tags[index] as T;
      if (kind.empty(tag)) continue;
      held.tags[index] = kind.none();
      this.#push(nodeSlot(child), tag);
    }
    const gone = this.#nodeMut(right);
    const { children, sums, tags, leaves } = gone;
    gone.children = [];
    gone.sums = [];
    gone.tags = [];
    for (const moved of children) {
      const slot = leaves ? this.#leafMut(moved) : this.#nodeMut(moved);
      slot.parent = left;
      slot.dirty = true;
    }
    const held = this.#nodeMut(left);
    for (let index = 0; index < children.length; index++) {
      held.children.push(children[index] as number);
      held.sums.push(sums[index] as S);
      held.tags.push(tags[index] as T);
    }
    held.dirty = true;
    const parent = this.#nodeMut(node);
    parent.children.splice(at + 1, 1);
    parent.sums.splice(at + 1, 1);
    parent.tags.splice(at + 1, 1);
    this.#freed.push(nodeSlot(right));
    const sum = this.#before;
    this.#sumInto(sum, left);
    this.#entry(parent, at, sum);
    parent.dirty = true;
    this.#lift(node);
  }

  #visit(node: number, from: number, to: number, write: Write<U, T>): void {
    const kind = this.kind;
    this.#steps += 1;
    const held = this.#nodeMut(node);
    const leaves = held.leaves;
    let at = 0;
    const count = held.children.length;
    for (let index = 0; index < count; index++) {
      const child = held.children[index] as number;
      const end = at + kind.items(held.sums[index] as S);
      if (end > from && at < to) {
        if (write.kind === "tag" && from <= at && end <= to) {
          kind.absorbTag(held.tags[index] as T, write.tag);
          kind.cover(write.tag, held.sums[index] as S);
          held.dirty = true;
        } else {
          const own = held.tags[index] as T;
          held.tags[index] = kind.none();
          const low = Math.max(from, at) - at;
          const high = Math.min(to, end) - at;
          const fresh = held.sums[index] as S;
          if (leaves) {
            this.#push(leafSlot(child), own);
            this.#change(child, low, high, write);
            this.#leafInto(fresh, child);
          } else {
            this.#push(nodeSlot(child), own);
            this.#visit(child, low, high, write);
            this.#sumInto(fresh, child);
          }
          held.dirty = true;
        }
      }
      at = end;
      if (at >= to) break;
    }
  }

  #change(leaf: number, from: number, to: number, write: Write<U, T>): void {
    const kind = this.kind;
    this.#steps += 1;
    const low = this.#cutIn(this.#placeOf(leaf, from));
    const high = this.#cutIn(this.#placeOf(leaf, to));
    const start = low.span;
    const end = high.span;
    let removed: U[] = [];
    const held = this.#leafMut(leaf);
    const units = held.units;
    held.dirty = true;
    if (write.kind === "tag")
      for (let at = start; at < end; at++) kind.apply(write.tag, units[at] as U);
    else if (write.kind === "change")
      for (let at = start; at < end; at++) write.change(units[at] as U);
    else removed = units.splice(start, end - start);
    // Only runs the write touched, and their neighbours, can newly continue each other.
    let index = Math.max(0, start - 1);
    let stop = removed.length === 0 ? end : start;
    while (index + 1 < units.length && index <= stop) {
      if (kind.continues(units[index] as U, units[index + 1] as U)) {
        const [next] = units.splice(index + 1, 1);
        kind.absorb(units[index] as U, next as U);
        stop = Math.max(0, stop - 1);
      } else index += 1;
    }
    for (const unit of removed) this.#index.unfile(kind.key(unit), kind.last(unit));
    if (removed.length > 0) for (const unit of units) this.#index.set(kind.key(unit), leaf);
    if (units.length === 0) this.#emptied.push(leaf);
    else if (units.length > kind.cap) this.#grown.push(leaf);
    else if (units.length < kind.cap >> 2) this.#thin.push(leaf);
  }

  /** The insertion point before item `item` of `leaf`, counted from the leaf's start. */
  #placeOf(leaf: number, item: number): At {
    const kind = this.kind;
    const units = this.#leaf(leaf).units;
    let start = 0;
    for (let span = 0; span < units.length; span++) {
      const len = kind.len(units[span] as U);
      if (item < start + len) return { leaf, span, item: item - start };
      start += len;
    }
    return { leaf, span: units.length, item: 0 };
  }

  /** Whether `leaf` is the tree's only leaf: every node above it holds only it. */
  #alone(leaf: number): boolean {
    let node = this.#leaf(leaf).parent;
    while (node !== NIL) {
      const held = this.#node(node);
      if (held.children.length !== 1) return false;
      node = held.parent;
    }
    return true;
  }

  /**
   * Take an emptied leaf out of the tree, and every node it empties. Answers the node that lost a
   * child and still holds others.
   */
  #dropLeaf(leaf: number): number | undefined {
    if (this.#alone(leaf)) return undefined;
    this.#freed.push(leafSlot(leaf));
    let child = leaf;
    let node = this.#leaf(leaf).parent;
    while (node !== NIL) {
      const branch = this.#nodeMut(node);
      const at = branch.children.indexOf(child);
      branch.children.splice(at, 1);
      branch.sums.splice(at, 1);
      branch.tags.splice(at, 1);
      branch.dirty = true;
      if (branch.children.length > 0) {
        this.#lift(node);
        return node;
      }
      const above = branch.parent;
      this.#freed.push(nodeSlot(node));
      child = node;
      node = above;
    }
    return undefined;
  }

  /** Collapse a root over one node into that node. */
  #shrink(): void {
    const kind = this.kind;
    for (;;) {
      const held = this.#node(this.#root);
      if (held.leaves || held.children.length !== 1) return;
      const child = held.children[0] as number;
      const tag = kind.copyTag(held.tags[0] as T);
      kind.absorbTag(tag, this.#tag);
      this.#tag = tag;
      this.#freed.push(nodeSlot(this.#root));
      const top = this.#nodeMut(child);
      top.parent = NIL;
      top.dirty = true;
      this.#root = child;
      this.#height -= 1;
    }
  }

  /** The root node. */
  get root(): number {
    return this.#root;
  }

  /** The tag pending over the whole tree. */
  get tag(): T {
    return this.#tag;
  }

  /** A node's children, their sums and their tags. */
  node(node: number): Branch<S, T> {
    return this.#node(node);
  }

  leaf(leaf: number): readonly U[] {
    return this.#leaf(leaf).units;
  }

  /** The node a loaded slot hangs from; none for the root. */
  parent(slot: Slot): number | undefined {
    const held = slot.leaf ? this.#leaves.peek(slot.handle) : this.#nodes.peek(slot.handle);
    return held === undefined || held.parent === NIL ? undefined : held.parent;
  }

  /** Whether a slot changed since its owner last wrote it out; an unloaded one never did. */
  dirty(slot: Slot): boolean {
    const held = slot.leaf ? this.#leaves.peek(slot.handle) : this.#nodes.peek(slot.handle);
    return held !== undefined && held.need === undefined && held.dirty;
  }

  /** Record that a slot's owner has written it out. */
  clean(slot: Slot): void {
    if (slot.leaf) this.#leafMut(slot.handle).dirty = false;
    else this.#nodeMut(slot.handle).dirty = false;
  }

  /**
   * The slots emptied since the last call, which the tree reuses only from now on: their owner
   * forgets what it kept for them before a handle can name another slot.
   */
  freed(): Slot[] {
    const out = this.#freed;
    this.#freed = [];
    for (const slot of out) (slot.leaf ? this.#freeLeaves : this.#freeNodes).push(slot.handle);
    return out;
  }
}
