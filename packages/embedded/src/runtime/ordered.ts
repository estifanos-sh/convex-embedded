interface Node<T> {
  readonly item: T;
  readonly priority: number;
  readonly left: Node<T> | undefined;
  readonly right: Node<T> | undefined;
}

/**
 * An immutable ordered set: a treap whose every change copies only the path it walks, so a
 * reader holding an earlier `Ordered` keeps iterating that version while the owner moves on.
 * Priorities are drawn from the count of items inserted so far, which keeps the tree's shape,
 * and so its counted work, the same on every run.
 */
export class Ordered<T> {
  constructor(
    private readonly compare: (left: T, right: T) => number,
    private readonly root?: Node<T>,
    private readonly arrivals = 0,
  ) {}

  /** murmur3's 32-bit finalizer: consecutive counts land on well-spread priorities. */
  private static priority(count: number): number {
    let hash = Math.imul(count ^ (count >>> 16), 0x85ebca6b);
    hash = Math.imul(hash ^ (hash >>> 13), 0xc2b2ae35);
    return (hash ^ (hash >>> 16)) >>> 0;
  }

  /** The set with `item` in it, replacing an item that compares equal. */
  insert(item: T): Ordered<T> {
    const [below, rest] = this.split(this.root, item, false);
    const [, above] = this.split(rest, item, true);
    const arrivals = this.arrivals + 1;
    const node: Node<T> = {
      item,
      priority: Ordered.priority(arrivals),
      left: undefined,
      right: undefined,
    };
    return new Ordered(this.compare, this.join(this.join(below, node), above), arrivals);
  }

  delete(item: T): Ordered<T> {
    const [below, rest] = this.split(this.root, item, false);
    const [, above] = this.split(rest, item, true);
    return new Ordered(this.compare, this.join(below, above), this.arrivals);
  }

  /**
   * The items in order from the first one `start` accepts, or, descending, from the last one it
   * accepts. `start` is monotone in the direction walked: false before the start, true after it.
   */
  *walk(start: (item: T) => boolean, descending: boolean): Generator<T, void, undefined> {
    const path: Node<T>[] = [];
    for (let node = this.root; node !== undefined;) {
      if (start(node.item)) {
        path.push(node);
        node = descending ? node.right : node.left;
      } else {
        node = descending ? node.left : node.right;
      }
    }
    while (path.length > 0) {
      const node = path.pop();
      if (node === undefined) return;
      yield node.item;
      for (let next = descending ? node.left : node.right; next !== undefined;) {
        path.push(next);
        next = descending ? next.right : next.left;
      }
    }
  }

  /** Splits into the items before `item` and the rest; `through` moves `item` itself before. */
  private split(
    node: Node<T> | undefined,
    item: T,
    through: boolean,
  ): [Node<T> | undefined, Node<T> | undefined] {
    if (node === undefined) return [undefined, undefined];
    const order = this.compare(node.item, item);
    if (order < 0 || (through && order === 0)) {
      const [left, right] = this.split(node.right, item, through);
      return [{ ...node, right: left }, right];
    }
    const [left, right] = this.split(node.left, item, through);
    return [left, { ...node, left: right }];
  }

  private join(left: Node<T> | undefined, right: Node<T> | undefined): Node<T> | undefined {
    if (left === undefined) return right;
    if (right === undefined) return left;
    if (left.priority >= right.priority) return { ...left, right: this.join(left.right, right) };
    return { ...right, left: this.join(left, right.left) };
  }
}
