/** What a leaf or an unread child node holds: its entries and their bytes. */
export interface Weight {
  readonly count: number;
  readonly size: number;
}

interface Sum {
  count: number;
  size: number;
  positions: number;
}

/**
 * The positions of a tree update's leaves and unread child nodes, each with what it holds, and
 * once asked for, the sum under every prefix of them. A change moves only the sums of its
 * position's prefixes, so compaction reads a subtree's totals and positions at the cost of that
 * subtree, never of the tree.
 */
export class Totals {
  readonly #held = new Map<string, Weight>();
  #sums: Map<string, Sum> | undefined;

  constructor(entries: Iterable<readonly [string, Weight]>) {
    for (const [position, held] of entries) this.set(position, held);
  }

  has(position: string): boolean {
    return this.#held.has(position);
  }

  /** Every position, in the order it was first set. */
  keys(): IterableIterator<string> {
    return this.#held.keys();
  }

  set(position: string, held: Weight): void {
    const before = this.#held.get(position);
    if (before !== undefined) this.#move(position, before, -1);
    this.#held.set(position, held);
    this.#move(position, held, 1);
  }

  delete(position: string): void {
    const before = this.#held.get(position);
    if (before === undefined) return;
    this.#move(position, before, -1);
    this.#held.delete(position);
  }

  /** What every position `prefix` begins holds together. */
  sum(prefix: string): Weight {
    return this.#summed().get(prefix) ?? { count: 0, size: 0 };
  }

  /** Every position `prefix` begins, in position order. */
  under(prefix: string): string[] {
    const sums = this.#summed();
    const out: string[] = [];
    const pending = sums.has(prefix) ? [prefix] : [];
    for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
      if (this.#held.has(next)) out.push(next);
      for (const bit of ["1", "0"]) if (sums.has(next + bit)) pending.push(next + bit);
    }
    return out;
  }

  #summed(): Map<string, Sum> {
    if (this.#sums !== undefined) return this.#sums;
    this.#sums = new Map();
    for (const [position, held] of this.#held) this.#move(position, held, 1);
    return this.#sums;
  }

  #move(position: string, { count, size }: Weight, sign: 1 | -1): void {
    const sums = this.#sums;
    if (sums === undefined) return;
    for (let depth = 0; depth <= position.length; depth += 1) {
      const prefix = position.slice(0, depth);
      const sum = sums.get(prefix) ?? { count: 0, size: 0, positions: 0 };
      sum.count += sign * count;
      sum.size += sign * size;
      sum.positions += sign;
      if (sum.positions === 0) sums.delete(prefix);
      else sums.set(prefix, sum);
    }
  }
}
