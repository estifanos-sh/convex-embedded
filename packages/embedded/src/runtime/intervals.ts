import { Value } from "./value";

/**
 * One end of a range over index keys: a key prefix and the side of every key extending it that
 * the end stands on. A lower end that includes its prefix stands before every key extending it
 * (`side` -1), one that excludes it after them all (+1); an upper end the other way round. An end
 * never equals a key, so a key is inside a range or outside it. The empty prefix stands before
 * every key, or after them all: an unbounded end.
 */
export interface End {
  readonly key: readonly unknown[];
  readonly side: -1 | 1;
}

/** A range of index keys: `undefined` ends are unbounded. */
export interface Interval {
  readonly lower: End | undefined;
  readonly upper: End | undefined;
}

const FIRST: End = { key: [], side: -1 };
const LAST: End = { key: [], side: 1 };

interface Node<T> {
  readonly lower: End;
  readonly upper: End;
  readonly reader: T;
  readonly id: number;
  readonly priority: number;
  left: Node<T> | undefined;
  right: Node<T> | undefined;
  /** The highest upper end in the subtree. */
  reach: End;
}

/**
 * The readers of ranges over one index's keys, so a written row's key reaches the readers whose
 * range holds it in a logarithmic factor of their number plus those it reaches: a treap ordered
 * by lower end, each node knowing the highest upper end beneath it.
 */
export class Intervals<T> {
  #root: Node<T> | undefined;
  #next = 0;
  #size = 0;

  get size(): number {
    return this.#size;
  }

  /** Files `reader` under `interval`; the id returned removes it. */
  add(reader: T, interval: Interval): number {
    this.#next += 1;
    const upper = interval.upper ?? LAST;
    const node: Node<T> = {
      lower: interval.lower ?? FIRST,
      upper,
      reader,
      id: this.#next,
      priority: Intervals.#mix(this.#next),
      left: undefined,
      right: undefined,
      reach: upper,
    };
    this.#root = this.#insert(this.#root, node);
    this.#size += 1;
    return node.id;
  }

  delete(id: number, interval: Interval): void {
    this.#root = this.#remove(this.#root, id, interval.lower ?? FIRST);
  }

  /** Adds to `into` every reader whose range holds `key`, and to `examined` each it looked at. */
  stab(key: readonly unknown[], into: Set<T>, examined?: T[]): void {
    const pending: Node<T>[] = [];
    if (this.#root !== undefined) pending.push(this.#root);
    for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
      examined?.push(node.reader);
      if (!Intervals.after(node.reach, key)) continue;
      if (node.left !== undefined) pending.push(node.left);
      if (Intervals.after(node.lower, key)) continue;
      if (Intervals.after(node.upper, key)) into.add(node.reader);
      if (node.right !== undefined) pending.push(node.right);
    }
  }

  /** Whether `key` lies inside `interval`. */
  static holds(interval: Interval, key: readonly unknown[]): boolean {
    return (
      !Intervals.after(interval.lower ?? FIRST, key) && Intervals.after(interval.upper ?? LAST, key)
    );
  }

  /** Whether `end` stands after `key`. */
  static after(end: End, key: readonly unknown[]): boolean {
    for (const [at, part] of end.key.entries()) {
      const compared = Math.sign(Value.compare(part, key[at]));
      if (compared !== 0) return compared === 1;
    }
    return end.side === 1;
  }

  /** Where `a` stands against `b`: ends with equal keys and sides compare equal. */
  static #ends(a: End, b: End): number {
    for (const [at, part] of a.key.slice(0, b.key.length).entries()) {
      const compared = Math.sign(Value.compare(part, b.key[at]));
      if (compared !== 0) return compared;
    }
    if (a.key.length < b.key.length) return a.side;
    if (b.key.length < a.key.length) return -b.side;
    return Math.sign(a.side - b.side);
  }

  /** Lower ends in order, then ids, so every node has its own place. */
  static #before(lower: End, id: number, node: Node<unknown>): boolean {
    const compared = Intervals.#ends(lower, node.lower);
    return compared === 0 ? id < node.id : compared === -1;
  }

  static #update<T>(node: Node<T>): Node<T> {
    let reach = node.upper;
    for (const child of [node.left, node.right])
      if (child !== undefined && Intervals.#ends(child.reach, reach) === 1) reach = child.reach;
    node.reach = reach;
    return node;
  }

  /** A deterministic priority: the id's bits mixed, so the treap's shape is a function of ids. */
  static #mix(id: number): number {
    const mixed = Math.imul(id ^ (id >>> 16), 0x45d9f3b);
    return Math.imul(mixed ^ (mixed >>> 16), 0x45d9f3b);
  }

  #insert(root: Node<T> | undefined, node: Node<T>): Node<T> {
    if (root === undefined) return node;
    if (Intervals.#before(node.lower, node.id, root)) {
      root.left = this.#insert(root.left, node);
      if (root.left.priority > root.priority) return Intervals.#right(root);
    } else {
      root.right = this.#insert(root.right, node);
      if (root.right.priority > root.priority) return Intervals.#left(root);
    }
    return Intervals.#update(root);
  }

  #remove(root: Node<T> | undefined, id: number, lower: End): Node<T> | undefined {
    if (root === undefined) return undefined;
    if (root.id === id) {
      this.#size -= 1;
      return Intervals.#join(root.left, root.right);
    }
    if (Intervals.#before(lower, id, root)) root.left = this.#remove(root.left, id, lower);
    else root.right = this.#remove(root.right, id, lower);
    return Intervals.#update(root);
  }

  static #join<T>(left: Node<T> | undefined, right: Node<T> | undefined): Node<T> | undefined {
    if (left === undefined) return right;
    if (right === undefined) return left;
    if (left.priority > right.priority) {
      left.right = Intervals.#join(left.right, right);
      return Intervals.#update(left);
    }
    right.left = Intervals.#join(left, right.left);
    return Intervals.#update(right);
  }

  static #right<T>(node: Node<T>): Node<T> {
    const left = node.left;
    if (left === undefined) return node;
    node.left = left.right;
    left.right = Intervals.#update(node);
    return Intervals.#update(left);
  }

  static #left<T>(node: Node<T>): Node<T> {
    const right = node.right;
    if (right === undefined) return node;
    node.right = right.left;
    right.left = Intervals.#update(node);
    return Intervals.#update(right);
  }
}
