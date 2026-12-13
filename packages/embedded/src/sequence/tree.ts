/** {@link Positions} */
import { missing } from "./missing";
import { Slots } from "./slots";
import type { Positions } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Cost } from "../../../../docs/spec/principles.yaml";

const NODE_CHILDREN = 32;
const NIL = -1;

type Toward = "first" | "starts";
export interface Index<K> {
  floor(key: K): number | undefined;
  set(key: K, leaf: number): void;
  refile(key: K, last: K, leaf: number): void;
  unfile(key: K, last: K): void;
  clone(): Index<K>;
}

export interface Kind<U, S, T, K> {
  readonly cap: number;
  readonly tagged: boolean;
  key(unit: U): K;
  last(unit: U): K;
  len(unit: U): number;
  offset(unit: U, key: K): number | undefined;
  split(unit: U, at: number): U;
  continues(unit: U, next: U): boolean;
  absorb(unit: U, next: U): void;
  copy(unit: U): U;
  load(into: S, unit: U): void;
  assign(into: S, from: S): void;
  zero(): S;
  add(into: S, other: S): void;
  items(sum: S): number;
  none(): T;
  copyTag(tag: T): T;
  empty(tag: T): boolean;
  absorbTag(tag: T, outer: T): void;
  apply(tag: T, unit: U): void;
  cover(tag: T, sum: S): void;
  index(): Index<K>;
}

type Owner = object;

class Leaf<U> {
  constructor(
    public units: U[],
    public parent: number,
    public dirty: boolean,
    readonly owner: Owner,
  ) {}
}

class Node<S, T> {
  constructor(
    public children: number[],
    public sums: S[],
    public tags: T[],
    public parent: number,
    public leaves: boolean,
    public dirty: boolean,
    readonly owner: Owner,
  ) {}
}

export interface At {
  readonly leaf: number;
  readonly span: number;
  readonly item: number;
}

export interface Slot {
  readonly leaf: boolean;
  readonly handle: number;
}

const leafSlot = (handle: number): Slot => ({ leaf: true, handle });
const nodeSlot = (handle: number): Slot => ({ leaf: false, handle });

export interface Found<S, T> extends At {
  readonly before: S;
  readonly tag: T;
}

interface Cursor<S, T> {
  leaf: number;
  span: number;
  item: number;
  readonly before: S;
  tag: T;
}

export interface Branch<S, T> {
  readonly children: readonly number[];
  readonly sums: readonly S[];
  readonly tags: readonly T[];
  readonly leaves: boolean;
}

export type Write<U, T> =
  | { readonly kind: "tag"; readonly tag: T }
  | { readonly kind: "change"; readonly change: (unit: U) => void }
  | { readonly kind: "remove" };

export class Tree<U, S, T, K> {
  #leaves = new Slots<Leaf<U>>();
  #nodes = new Slots<Node<S, T>>();
  #owner: Owner = {};
  #root = 0;
  #height = 2;
  #tag: T;
  #index: Index<K>;
  #freeLeaves: number[] = [];
  #freeNodes: number[] = [];
  #freed: Slot[] = [];
  #steps = 0;
  readonly #scratch: S;
  readonly #before: S;
  readonly #found: Cursor<S, T>;
  readonly #none: T;
  readonly #zero: S;
  readonly #total: S;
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
    this.#leaves.push(new Leaf<U>([], 0, true, this.#owner));
    this.#nodes.push(new Node([0], [kind.zero()], [kind.none()], NIL, true, true, this.#owner));
    this.#tag = kind.none();
    this.#index = kind.index();
  }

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

  #leafMut(leaf: number): Leaf<U> {
    const held = this.#leaves.get(leaf);
    if (held.owner === this.#owner) return held;
    const kind = this.kind;
    const own = new Leaf(
      held.units.map((unit) => kind.copy(unit)),
      held.parent,
      held.dirty,
      this.#owner,
    );
    this.#leaves.set(leaf, own);
    return own;
  }

  #nodeMut(node: number): Node<S, T> {
    const held = this.#nodes.get(node);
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
    );
    this.#nodes.set(node, own);
    return own;
  }

  #copy(sum: S): S {
    const out = this.kind.zero();
    this.kind.assign(out, sum);
    return out;
  }

  protected unitsOf(leaf: number): U[] {
    return this.#leafMut(leaf).units;
  }

  protected fileUnder(key: K, leaf: number): void {
    this.#index.set(key, leaf);
  }

  protected unitMut(at: At): U {
    return this.#leafMut(at.leaf).units[at.span] ?? missing();
  }

  get steps(): number {
    return this.#steps;
  }

  #sumInto(into: S, node: number): void {
    const kind = this.kind;
    kind.assign(into, this.#zero);
    const sums = this.#nodes.get(node).sums;
    for (let at = 0; at < sums.length; at++) kind.add(into, sums[at] ?? missing());
  }

  #leafInto(into: S, leaf: number): void {
    const kind = this.kind;
    kind.assign(into, this.#zero);
    const scratch = this.#scratch;
    const units = this.#leaves.get(leaf).units;
    for (let at = 0; at < units.length; at++) {
      kind.load(scratch, units[at] ?? missing());
      kind.add(into, scratch);
    }
  }

  #within(own: T, outer: T): T {
    const kind = this.kind;
    if (kind.empty(own)) return outer;
    if (kind.empty(outer)) return own;
    const inner = kind.copyTag(own);
    kind.absorbTag(inner, outer);
    return inner;
  }

  #seen(tag: T, sum: S): S {
    const kind = this.kind;
    if (kind.empty(tag)) return sum;
    const scratch = this.#scratch;
    kind.assign(scratch, sum);
    kind.cover(tag, scratch);
    return scratch;
  }

  #unit(tag: T, unit: U, bare: boolean): S {
    const kind = this.kind;
    const scratch = this.#scratch;
    kind.load(scratch, unit);
    if (!bare) kind.cover(tag, scratch);
    return scratch;
  }

  total(): S {
    const sum = this.#total;
    this.#sumInto(sum, this.#root);
    if (!this.kind.empty(this.#tag)) this.kind.cover(this.#tag, sum);
    return sum;
  }

  height(): number {
    return this.#height;
  }

  #entry(held: Node<S, T>, at: number, sum: S): void {
    const into = held.sums[at] ?? missing();
    this.kind.assign(into, sum);
    const tag = held.tags[at] ?? missing();
    if (!this.kind.empty(tag)) this.kind.cover(tag, into);
  }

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
      const parent = this.#nodes.get(node).parent;
      if (parent === NIL) return;
      const held = this.#nodeMut(parent);
      this.#sumInto(sum, node);
      this.#entry(held, held.children.indexOf(node), sum);
      held.dirty = true;
      node = parent;
    }
  }

  #bump(leaf: number, gained: S): void {
    const kind = this.kind;
    this.#leafMut(leaf).dirty = true;
    let child = leaf;
    let node = this.#leaves.get(leaf).parent;
    while (node !== NIL) {
      const held = this.#nodeMut(node);
      const at = held.children.indexOf(child);
      const tag = held.tags[at] ?? missing();
      if (!kind.empty(tag)) kind.cover(tag, gained);
      kind.add(held.sums[at] ?? missing(), gained);
      held.dirty = true;
      child = node;
      node = held.parent;
    }
  }

  span(at: At): U {
    return this.#leaves.get(at.leaf).units[at.span] ?? missing();
  }

  #first(node: number): number {
    let held = this.#nodes.get(node);
    for (;;) {
      const child = held.children[0] ?? missing();
      if (held.leaves) return child;
      held = this.#nodes.get(child);
    }
  }

  start(): At {
    return { leaf: this.#first(this.#root), span: 0, item: 0 };
  }

  #next(leaf: number): number | undefined {
    let child = leaf;
    let node = this.#leaves.get(leaf).parent;
    while (node !== NIL) {
      const held = this.#nodes.get(node);
      const at = held.children.indexOf(child) + 1;
      if (at < held.children.length) {
        const next = held.children[at] ?? missing();
        return held.leaves ? next : this.#first(next);
      }
      child = node;
      node = held.parent;
    }
    return undefined;
  }

  item(start: At): At | undefined {
    let at = start;
    for (;;) {
      if (at.span < this.#leaves.get(at.leaf).units.length) return at;
      const next = this.#next(at.leaf);
      if (next === undefined) return undefined;
      at = { leaf: next, span: 0, item: 0 };
    }
  }

  after(at: At): At {
    return at.item + 1 < this.kind.len(this.span(at))
      ? { leaf: at.leaf, span: at.span, item: at.item + 1 }
      : { leaf: at.leaf, span: at.span + 1, item: 0 };
  }

  past(at: At): At {
    return { leaf: at.leaf, span: at.span + 1, item: 0 };
  }

  seek(measure: (sum: S) => number, start: number): Found<S, T> | undefined {
    const kind = this.kind;
    let index = start;
    let node = this.#root;
    let tag = this.#tag;
    const before = this.#before;
    kind.assign(before, this.#zero);
    for (;;) {
      this.#steps += 1;
      const held = this.#nodes.get(node);
      const sums = held.sums;
      let at = 0;
      for (; at < sums.length; at++) {
        const seen = this.#seen(tag, sums[at] ?? missing());
        const here = measure(seen);
        if (index < here) break;
        index -= here;
        kind.add(before, seen);
      }
      if (at === sums.length) return undefined;
      const child = held.children[at] ?? missing();
      tag = this.#within(held.tags[at] ?? missing(), tag);
      if (!held.leaves) {
        node = child;
        continue;
      }
      this.#steps += 1;
      const bare = kind.empty(tag);
      const units = this.#leaves.get(child).units;
      for (let span = 0; span < units.length; span++) {
        const seen = this.#unit(tag, units[span] ?? missing(), bare);
        const here = measure(seen);
        if (index < here) return this.#at(child, span, index, tag);
        index -= here;
        kind.add(before, seen);
      }
      return undefined;
    }
  }

  prefix(at: At): Found<S, T> {
    const kind = this.kind;
    this.#steps += 1;
    const leaf = this.#leaves.get(at.leaf);
    const sum = this.#before;
    kind.assign(sum, this.#zero);
    const upto = Math.min(at.span, leaf.units.length);
    for (let span = 0; span < upto; span++)
      kind.add(sum, this.#unit(this.#tag, leaf.units[span] ?? missing(), true));
    let tag: T | undefined;
    let child = at.leaf;
    let node = leaf.parent;
    while (node !== NIL) {
      this.#steps += 1;
      const held = this.#nodes.get(node);
      const index = held.children.indexOf(child);
      const own = held.tags[index] ?? missing();
      if (!kind.empty(own)) {
        kind.cover(own, sum);
        if (tag === undefined) tag = kind.copyTag(own);
        else kind.absorbTag(tag, own);
      }
      for (let prior = 0; prior < index; prior++) kind.add(sum, held.sums[prior] ?? missing());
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

  find(key: K): At | undefined {
    const leaf = this.#index.floor(key);
    if (leaf === undefined) return undefined;
    const held = this.#leaves.peek(leaf);
    if (held === undefined) return undefined;
    const kind = this.kind;
    const units = held.units;
    for (let span = 0; span < units.length; span++) {
      const item = kind.offset(units[span] ?? missing(), key);
      if (item !== undefined) return { leaf, span, item };
    }
    return undefined;
  }

  #cutIn(at: At): At {
    if (at.item === 0) return at;
    const leaf = this.#leafMut(at.leaf);
    const tail = this.kind.split(leaf.units[at.span] ?? missing(), at.item);
    leaf.units.splice(at.span + 1, 0, tail);
    leaf.dirty = true;
    return { leaf: at.leaf, span: at.span + 1, item: 0 };
  }

  protected cut(place: At): At {
    const at = this.#cutIn(place);
    if (this.#leaves.get(at.leaf).units.length > this.kind.cap) return this.#splitLeaf(at.leaf, at);
    return at;
  }

  #unfold(leaf: number): void {
    if (this.#bare(leaf)) return;
    const kind = this.kind;
    const path: number[] = [];
    let node = this.#leaves.get(leaf).parent;
    while (node !== NIL) {
      path.push(node);
      node = this.#nodes.get(node).parent;
    }
    if (!kind.empty(this.#tag)) {
      const tag = this.#tag;
      this.#tag = kind.none();
      this.#push(nodeSlot(this.#root), tag);
    }
    for (let depth = path.length - 1; depth >= 0; depth--) {
      const child = depth === 0 ? leafSlot(leaf) : nodeSlot(path[depth - 1] ?? missing());
      const read = this.#nodes.get(path[depth] ?? missing());
      if (kind.empty(read.tags[read.children.indexOf(child.handle)] ?? missing())) continue;
      const held = this.#nodeMut(path[depth] ?? missing());
      const at = held.children.indexOf(child.handle);
      const tag = held.tags[at] ?? missing();
      held.tags[at] = kind.none();
      held.dirty = true;
      this.#push(child, tag);
    }
  }

  #bare(leaf: number): boolean {
    const kind = this.kind;
    if (!kind.tagged) return true;
    if (!kind.empty(this.#tag)) return false;
    let child = leaf;
    let node = this.#leaves.get(leaf).parent;
    while (node !== NIL) {
      const held = this.#nodes.get(node);
      if (!kind.empty(held.tags[held.children.indexOf(child)] ?? missing())) return false;
      child = node;
      node = held.parent;
    }
    return true;
  }

  #push(slot: Slot, tag: T): void {
    const kind = this.kind;
    if (kind.empty(tag)) return;
    if (slot.leaf) {
      const held = this.#leafMut(slot.handle);
      const units = held.units;
      for (const unit of units) kind.apply(tag, unit);
      held.dirty = true;
      let index = 0;
      while (index + 1 < units.length) {
        const unit = units[index] ?? missing();
        const next = units[index + 1] ?? missing();
        if (kind.continues(unit, next)) {
          units.splice(index + 1, 1);
          kind.absorb(unit, next);
        } else index += 1;
      }
      return;
    }
    const held = this.#nodeMut(slot.handle);
    for (let at = 0; at < held.tags.length; at++) {
      kind.absorbTag(held.tags[at] ?? missing(), tag);
      kind.cover(tag, held.sums[at] ?? missing());
    }
    held.dirty = true;
  }

  insert(place: At, unit: U): At {
    const kind = this.kind;
    let at = place;
    if (!this.#bare(at.leaf)) {
      let item = at.item;
      const units = this.#leaves.get(at.leaf).units;
      for (let span = 0; span < at.span; span++) item += kind.len(units[span] ?? missing());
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
    if (next !== undefined && kind.continues(units[into] ?? missing(), next)) {
      units.splice(into + 1, 1);
      kind.absorb(units[into] ?? missing(), next);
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
    const fresh = this.#allocLeaf(new Leaf(units, parent, true, this.#owner));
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
    const tag = kind.copyTag(held.tags[at - 1] ?? missing());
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
      new Node(children, sums, tags, parent, leaves, true, this.#owner),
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

  /** {@link Cost} */
  kept(keep: (sum: S) => boolean): U[] {
    const out: U[] = [];
    this.#gather(nodeSlot(this.#root), this.#tag, out, keep);
    return out;
  }

  runs(): U[] {
    const out: U[] = [];
    this.#gather(nodeSlot(this.#root), this.#tag, out);
    return out;
  }

  #gather(slot: Slot, tag: T, out: U[], keep?: (sum: S) => boolean): void {
    const kind = this.kind;
    if (slot.leaf) {
      for (const unit of this.#leaves.get(slot.handle).units) {
        const copy = kind.copy(unit);
        kind.apply(tag, copy);
        out.push(copy);
      }
      return;
    }
    const held = this.#nodes.get(slot.handle);
    for (let at = 0; at < held.children.length; at++) {
      const sum = held.sums[at];
      if (keep !== undefined && sum !== undefined && !keep(sum)) continue;
      const inner = this.#within(held.tags[at] ?? missing(), tag);
      const child = held.children[at] ?? missing();
      this.#gather(held.leaves ? leafSlot(child) : nodeSlot(child), inner, out, keep);
    }
  }

  search(
    from: number,
    upto: number,
    test: (sum: S) => boolean,
    hit: (unit: U) => boolean,
    starts: boolean,
  ): number | undefined {
    return this.#searched(from, upto, test, hit, starts ? "starts" : "first");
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
    if (!slot.leaf) {
      const held = this.#nodes.get(slot.handle);
      const count = held.children.length;
      let at = start;
      for (let index = 0; index < count; index++) {
        const sum = held.sums[index] ?? missing();
        const low = at;
        const high = at + kind.items(sum);
        if (high > from && low < to && test(this.#seen(tag, sum))) {
          const inner = this.#within(held.tags[index] ?? missing(), tag);
          const child = held.children[index] ?? missing();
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
        at = high;
        if (at >= to) break;
      }
      return undefined;
    }
    const empty = kind.empty(tag);
    const units = this.#leaves.get(slot.handle).units;
    const count = units.length;
    let at = start;
    for (let step = 0; step < count; step++) {
      const unit = units[step];
      if (unit === undefined) break;
      const low = at;
      const high = at + kind.len(unit);
      if (high > from && low < to && !(toward === "starts" && low < from)) {
        let found: boolean;
        if (empty) found = hit(unit);
        else {
          const copy = kind.copy(unit);
          kind.apply(tag, copy);
          found = hit(copy);
        }
        if (found) return Math.max(low, from);
      }
      at = high;
      if (at >= to) break;
    }
    return undefined;
  }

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
      if (this.#leaves.get(leaf).units.length > kind.cap)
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

  #mend(leaf: number): number | undefined {
    const cap = this.kind.cap;
    const held = this.#leaves.get(leaf);
    if (held.parent === NIL || held.units.length >= cap >> 2) return undefined;
    const node = held.parent;
    const children = this.#nodes.get(node).children;
    const at = children.indexOf(leaf);
    const fits = (a: number, b: number) =>
      this.#leaves.get(a).units.length + this.#leaves.get(b).units.length <= cap >> 1;
    let left: number;
    if (at + 1 < children.length && fits(leaf, children[at + 1] ?? missing())) left = at;
    else if (at > 0 && fits(children[at - 1] ?? missing(), leaf)) left = at - 1;
    else return undefined;
    this.#join(node, left);
    return node;
  }

  #join(node: number, at: number): void {
    const kind = this.kind;
    const read = this.#nodes.get(node);
    const left = read.children[at] ?? missing();
    const right = read.children[at + 1] ?? missing();
    for (const [index, leaf] of [
      [at, left],
      [at + 1, right],
    ] as const) {
      const held = this.#nodeMut(node);
      const tag = held.tags[index] ?? missing();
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

  #mendNode(start: number): void {
    let node = start;
    for (;;) {
      const held = this.#nodes.get(node);
      if (
        node === this.#root ||
        held.children.length === 0 ||
        held.children.length >= NODE_CHILDREN >> 2
      )
        return;
      const parent = held.parent;
      const siblings = this.#nodes.get(parent).children;
      const at = siblings.indexOf(node);
      const fits = (a: number, b: number) =>
        this.#nodes.get(a).children.length + this.#nodes.get(b).children.length <=
        NODE_CHILDREN >> 1;
      let left: number;
      if (at + 1 < siblings.length && fits(node, siblings[at + 1] ?? missing())) left = at;
      else if (at > 0 && fits(siblings[at - 1] ?? missing(), node)) left = at - 1;
      else return;
      this.#adjoin(parent, left);
      node = parent;
    }
  }

  #adjoin(node: number, at: number): void {
    const kind = this.kind;
    const read = this.#nodes.get(node);
    const left = read.children[at] ?? missing();
    const right = read.children[at + 1] ?? missing();
    for (const [index, child] of [
      [at, left],
      [at + 1, right],
    ] as const) {
      const held = this.#nodeMut(node);
      const tag = held.tags[index] ?? missing();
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
      held.children.push(children[index] ?? missing());
      held.sums.push(sums[index] ?? missing());
      held.tags.push(tags[index] ?? missing());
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
      const child = held.children[index] ?? missing();
      const end = at + kind.items(held.sums[index] ?? missing());
      if (end > from && at < to) {
        if (write.kind === "tag" && from <= at && end <= to) {
          kind.absorbTag(held.tags[index] ?? missing(), write.tag);
          kind.cover(write.tag, held.sums[index] ?? missing());
          held.dirty = true;
        } else {
          const own = held.tags[index] ?? missing();
          held.tags[index] = kind.none();
          const low = Math.max(from, at) - at;
          const high = Math.min(to, end) - at;
          const fresh = held.sums[index] ?? missing();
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
      for (let at = start; at < end; at++) kind.apply(write.tag, units[at] ?? missing());
    else if (write.kind === "change")
      for (let at = start; at < end; at++) write.change(units[at] ?? missing());
    else removed = units.splice(start, end - start);
    let index = Math.max(0, start - 1);
    let stop = removed.length === 0 ? end : start;
    while (index + 1 < units.length && index <= stop) {
      const unit = units[index] ?? missing();
      const next = units[index + 1] ?? missing();
      if (kind.continues(unit, next)) {
        units.splice(index + 1, 1);
        kind.absorb(unit, next);
        stop = Math.max(0, stop - 1);
      } else index += 1;
    }
    for (const unit of removed) this.#index.unfile(kind.key(unit), kind.last(unit));
    if (removed.length > 0) for (const unit of units) this.#index.set(kind.key(unit), leaf);
    if (units.length === 0) this.#emptied.push(leaf);
    else if (units.length > kind.cap) this.#grown.push(leaf);
    else if (units.length < kind.cap >> 2) this.#thin.push(leaf);
  }

  #placeOf(leaf: number, item: number): At {
    const kind = this.kind;
    const units = this.#leaves.get(leaf).units;
    let start = 0;
    for (let span = 0; span < units.length; span++) {
      const len = kind.len(units[span] ?? missing());
      if (item < start + len) return { leaf, span, item: item - start };
      start += len;
    }
    return { leaf, span: units.length, item: 0 };
  }

  #alone(leaf: number): boolean {
    let node = this.#leaves.get(leaf).parent;
    while (node !== NIL) {
      const held = this.#nodes.get(node);
      if (held.children.length !== 1) return false;
      node = held.parent;
    }
    return true;
  }

  #dropLeaf(leaf: number): number | undefined {
    if (this.#alone(leaf)) return undefined;
    this.#freed.push(leafSlot(leaf));
    let child = leaf;
    let node = this.#leaves.get(leaf).parent;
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

  #shrink(): void {
    const kind = this.kind;
    for (;;) {
      const held = this.#nodes.get(this.#root);
      if (held.leaves || held.children.length !== 1) return;
      const child = held.children[0] ?? missing();
      const tag = kind.copyTag(held.tags[0] ?? missing());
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

  get root(): number {
    return this.#root;
  }

  get tag(): T {
    return this.#tag;
  }

  node(node: number): Branch<S, T> {
    return this.#nodes.get(node);
  }

  leaf(leaf: number): readonly U[] {
    return this.#leaves.get(leaf).units;
  }

  parent(slot: Slot): number | undefined {
    const held = slot.leaf ? this.#leaves.peek(slot.handle) : this.#nodes.peek(slot.handle);
    return held === undefined || held.parent === NIL ? undefined : held.parent;
  }

  dirty(slot: Slot): boolean {
    const held = slot.leaf ? this.#leaves.peek(slot.handle) : this.#nodes.peek(slot.handle);
    return held !== undefined && held.dirty;
  }

  clean(slot: Slot): void {
    if (slot.leaf) this.#leafMut(slot.handle).dirty = false;
    else this.#nodeMut(slot.handle).dirty = false;
  }

  freed(): Slot[] {
    const out = this.#freed;
    this.#freed = [];
    for (const slot of out) (slot.leaf ? this.#freeLeaves : this.#freeNodes).push(slot.handle);
    return out;
  }
}
