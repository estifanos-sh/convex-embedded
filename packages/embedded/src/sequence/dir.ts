/**
 * A sequence its clones share (`Slots`' chunks, `Starts`' buckets): its elements in a tree of at
 * most `FAN` children a node, each child with the elements under it. A clone costs a count; a
 * write copies the nodes on the path to what it changes while another clone may still hold them,
 * so it costs a logarithm of the sequence, never the sequence. A node a removal leaves thin is
 * kept. `crates/sequence/src/dir.rs` `Dir` is the same.
 */
import { EmbeddedInvariantError } from "../lib/error";

/** Children a node holds at most before it splits. */
const FAN = 64;

interface Leaf<C> {
  readonly kind: "leaf";
  readonly items: C[];
  /** The sequence that may change it in place. */
  readonly owner: object;
}

interface Branch<C> {
  readonly kind: "branch";
  /** The elements under each child. */
  readonly counts: number[];
  readonly children: Node<C>[];
  readonly owner: object;
}

type Node<C> = Leaf<C> | Branch<C>;

/** The child of `branch` holding element `index`, and the element's index under it. */
function child<C>(branch: Branch<C>, index: number): [number, number] {
  let at = 0;
  let under = index;
  while (under >= (branch.counts[at] as number)) {
    under -= branch.counts[at] as number;
    at += 1;
  }
  return [at, under];
}

export class Dir<C> {
  #root: Node<C>;
  #length = 0;
  #owner: object = {};

  constructor() {
    this.#root = { kind: "leaf", items: [], owner: this.#owner };
  }

  get length(): number {
    return this.#length;
  }

  /** Element `index`, or none past the end. */
  peek(index: number): C | undefined {
    if (index < 0 || index >= this.#length) return undefined;
    let node = this.#root;
    let under = index;
    while (node.kind === "branch") {
      const [at, rest] = child(node, under);
      node = node.children[at] as Node<C>;
      under = rest;
    }
    return node.items[under];
  }

  at(index: number): C {
    if (index < 0 || index >= this.#length)
      throw new EmbeddedInvariantError("sequence: an element past the directory");
    return this.peek(index) as C;
  }

  /** `node`, copied first unless this sequence alone may hold it. */
  #own(node: Node<C>): Node<C> {
    if (node.owner === this.#owner) return node;
    return node.kind === "leaf"
      ? { kind: "leaf", items: [...node.items], owner: this.#owner }
      : {
          kind: "branch",
          counts: [...node.counts],
          children: [...node.children],
          owner: this.#owner,
        };
  }

  set(index: number, value: C): void {
    if (index < 0 || index >= this.#length)
      throw new EmbeddedInvariantError("sequence: an element past the directory");
    this.#root = this.#own(this.#root);
    let node = this.#root;
    let under = index;
    while (node.kind === "branch") {
      const [at, rest] = child(node, under);
      const owned = this.#own(node.children[at] as Node<C>);
      node.children[at] = owned;
      node = owned;
      under = rest;
    }
    node.items[under] = value;
  }

  push(value: C): void {
    this.insert(this.#length, value);
  }

  /** Insert `value` before element `index`, or at the end past it. */
  insert(index: number, value: C): void {
    const at = Math.min(index, this.#length);
    this.#length += 1;
    this.#root = this.#own(this.#root);
    const right = this.#put(this.#root, at, value);
    if (right !== undefined)
      this.#root = {
        kind: "branch",
        counts: [this.#length - right[0], right[0]],
        children: [this.#root, right[1]],
        owner: this.#owner,
      };
  }

  /** Insert `value` at `index` under `node`, which this sequence owns; the right half it split off. */
  #put(node: Node<C>, index: number, value: C): [number, Node<C>] | undefined {
    if (node.kind === "leaf") {
      node.items.splice(index, 0, value);
      if (node.items.length <= FAN) return undefined;
      const tail = node.items.splice(node.items.length >> 1);
      return [tail.length, { kind: "leaf", items: tail, owner: this.#owner }];
    }
    const last = node.children.length - 1;
    let at = 0;
    let under = index;
    while (at < last && under > (node.counts[at] as number)) {
      under -= node.counts[at] as number;
      at += 1;
    }
    const owned = this.#own(node.children[at] as Node<C>);
    node.children[at] = owned;
    node.counts[at] = (node.counts[at] as number) + 1;
    const split = this.#put(owned, under, value);
    if (split !== undefined) {
      node.counts[at] = (node.counts[at] as number) - split[0];
      node.counts.splice(at + 1, 0, split[0]);
      node.children.splice(at + 1, 0, split[1]);
    }
    if (node.children.length <= FAN) return undefined;
    const half = node.children.length >> 1;
    const counts = node.counts.splice(half);
    const children = node.children.splice(half);
    return [
      counts.reduce((sum, count) => sum + count, 0),
      { kind: "branch", counts, children, owner: this.#owner },
    ];
  }

  /** Remove element `index`. */
  remove(index: number): void {
    if (index < 0 || index >= this.#length)
      throw new EmbeddedInvariantError("sequence: an element past the directory");
    this.#root = this.#own(this.#root);
    this.#take(this.#root, index);
    this.#length -= 1;
    if (this.#length === 0) this.#root = { kind: "leaf", items: [], owner: this.#owner };
    while (this.#root.kind === "branch" && this.#root.children.length === 1)
      this.#root = this.#root.children[0] as Node<C>;
  }

  #take(node: Node<C>, index: number): void {
    if (node.kind === "leaf") {
      node.items.splice(index, 1);
      return;
    }
    const [at, under] = child(node, index);
    const owned = this.#own(node.children[at] as Node<C>);
    node.children[at] = owned;
    node.counts[at] = (node.counts[at] as number) - 1;
    this.#take(owned, under);
    if (node.counts[at] === 0) {
      node.counts.splice(at, 1);
      node.children.splice(at, 1);
    }
  }

  /** The number of leading elements `holds` accepts, of a sequence it accepts a prefix of. */
  partition(holds: (value: C) => boolean): number {
    let node = this.#root;
    let before = 0;
    while (node.kind === "branch") {
      let low = 0;
      let high = node.children.length;
      while (low < high) {
        const middle = (low + high) >> 1;
        if (holds(Dir.#first(node.children[middle] as Node<C>))) low = middle + 1;
        else high = middle;
      }
      if (low === 0) return before;
      for (let at = 0; at < low - 1; at++) before += node.counts[at] as number;
      node = node.children[low - 1] as Node<C>;
    }
    let low = 0;
    let high = node.items.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (holds(node.items[middle] as C)) low = middle + 1;
      else high = middle;
    }
    return before + low;
  }

  /** A node's first element: every node a tree keeps holds one. */
  static #first<C>(this: void, node: Node<C>): C {
    let held = node;
    while (held.kind === "branch") held = held.children[0] as Node<C>;
    return held.items[0] as C;
  }

  /** Every element, in order. */
  *values(): Generator<C, void, undefined> {
    const stack: Node<C>[] = [this.#root];
    for (;;) {
      const node = stack.pop();
      if (node === undefined) return;
      if (node.kind === "leaf") yield* node.items;
      else
        for (let at = node.children.length - 1; at >= 0; at--)
          stack.push(node.children[at] as Node<C>);
    }
  }

  /** The same sequence, its nodes shared until either changes them. */
  clone(): Dir<C> {
    const out = new Dir<C>();
    out.#root = this.#root;
    out.#length = this.#length;
    this.#owner = {};
    return out;
  }
}
