/**
 * One table's documents in one index's order, persistent: a write returns a new order sharing
 * every node off the written document's path, so keeping an index costs a write a logarithmic
 * factor, and a range reads what it finds and the path to it, never the table (principles.Cost). A
 * treap whose priorities are its keys' hashes, so its shape is the same for the same rows.
 */
type Node<V> = {
  readonly key: string;
  readonly value: V;
  readonly priority: number;
  readonly left: Node<V> | undefined;
  readonly right: Node<V> | undefined;
};

/** Where a range's walk stands: how many nodes it looked at, so far. */
export type Walked = { looked: number };

export class Ordered<V> {
  readonly #root: Node<V> | undefined;

  constructor(
    readonly compare: (a: V, b: V) => number,
    root?: Node<V>,
  ) {
    this.#root = root;
  }

  /** The order with `value` at `key`. */
  with(key: string, value: V): Ordered<V> {
    return new Ordered(this.compare, this.#put(this.#root, key, value, Ordered.#priority(key)));
  }

  /** The order without the `value` at `key`. */
  without(key: string, value: V): Ordered<V> {
    return new Ordered(this.compare, this.#cut(this.#root, key, value));
  }

  /**
   * The values in order, ascending or `desc`ending, from the first that `skip` does not hold of:
   * `skip` holds of a prefix of the walk's order and of nothing after it. `walked` counts the
   * nodes the descent and the walk look at.
   */
  *from(desc: boolean, skip: (value: V) => boolean, walked: Walked): IterableIterator<V> {
    const path: Node<V>[] = [];
    for (let node = this.#root; node !== undefined;) {
      walked.looked += 1;
      if (skip(node.value)) node = desc ? node.left : node.right;
      else {
        path.push(node);
        node = desc ? node.right : node.left;
      }
    }
    for (let node = path.pop(); node !== undefined; node = path.pop()) {
      yield node.value;
      for (let next = desc ? node.left : node.right; next !== undefined;) {
        walked.looked += 1;
        path.push(next);
        next = desc ? next.right : next.left;
      }
    }
  }

  #before(key: string, value: V, node: Node<V>): boolean {
    const at = this.compare(value, node.value);
    return at < 0 || (at === 0 && key < node.key);
  }

  #put(node: Node<V> | undefined, key: string, value: V, priority: number): Node<V> {
    if (node === undefined) return { key, value, priority, left: undefined, right: undefined };
    if (this.#before(key, value, node)) {
      const left = this.#put(node.left, key, value, priority);
      return left.priority > node.priority
        ? { ...left, right: { ...node, left: left.right } }
        : { ...node, left };
    }
    const right = this.#put(node.right, key, value, priority);
    return right.priority > node.priority
      ? { ...right, left: { ...node, right: right.left } }
      : { ...node, right };
  }

  #cut(node: Node<V> | undefined, key: string, value: V): Node<V> | undefined {
    if (node === undefined) return undefined;
    if (node.key === key) return Ordered.#joined(node.left, node.right);
    return this.#before(key, value, node)
      ? { ...node, left: this.#cut(node.left, key, value) }
      : { ...node, right: this.#cut(node.right, key, value) };
  }

  /** `a` and `b` as one, every value of `a` before every one of `b`. */
  static #joined<V>(a: Node<V> | undefined, b: Node<V> | undefined): Node<V> | undefined {
    if (a === undefined) return b;
    if (b === undefined) return a;
    return a.priority > b.priority
      ? { ...a, right: Ordered.#joined(a.right, b) }
      : { ...b, left: Ordered.#joined(a, b.left) };
  }

  /** FNV-1a over the key's code units. */
  static #priority(key: string): number {
    let hash = 0x811c9dc5;
    for (let at = 0; at < key.length; at += 1)
      hash = Math.imul(hash ^ key.charCodeAt(at), 0x01000193);
    return hash >>> 0;
  }
}
