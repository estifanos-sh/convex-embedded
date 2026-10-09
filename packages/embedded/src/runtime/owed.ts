/**
 * Each item that owes an answer, with the sequence of the first change it owes one for, and the
 * oldest of them in a logarithmic factor: a binary min-heap whose entries an item's later `owe`
 * or `pay` makes stale, dropped when they surface or when they outnumber the live ones.
 */
export class Owed<T> {
  private readonly from = new Map<T, number>();
  private heap: Array<{ seq: number; item: T }> = [];

  /** `item` owes an answer for the changes from `seq` on. */
  owe(item: T, seq: number): void {
    const owed = this.from.get(item);
    if (owed !== undefined && owed <= seq) return;
    this.from.set(item, seq);
    this.push({ seq, item });
    this.compact();
  }

  /** `item` answered at or after every change it owed; whether it owed any. */
  pay(item: T): boolean {
    if (!this.from.delete(item)) return false;
    this.compact();
    return true;
  }

  /** The sequence of the oldest change any item owes an answer for. */
  get oldest(): number {
    for (let top = this.heap[0]; top !== undefined; top = this.heap[0]) {
      if (this.from.get(top.item) === top.seq) return top.seq;
      this.pop();
    }
    return Number.POSITIVE_INFINITY;
  }

  // Rebuilding costs the live entries, fewer than the stale ones it drops, so each entry pushed
  // pays for its own removal.
  private compact(): void {
    if (this.heap.length <= 2 * this.from.size) return;
    this.heap = [];
    for (const [item, seq] of this.from) this.push({ seq, item });
  }

  private push(entry: { seq: number; item: T }): void {
    const { heap } = this;
    heap.push(entry);
    let at = heap.length - 1;
    while (at > 0) {
      const parent = (at - 1) >> 1;
      const above = heap[parent];
      if (above === undefined || above.seq <= entry.seq) break;
      heap[at] = above;
      at = parent;
    }
    heap[at] = entry;
  }

  private pop(): void {
    const { heap } = this;
    const last = heap.pop();
    if (last === undefined || heap.length === 0) return;
    let at = 0;
    for (;;) {
      const left = 2 * at + 1;
      const right = left + 1;
      let child = left;
      const [l, r] = [heap[left], heap[right]];
      if (l === undefined) break;
      if (r !== undefined && r.seq < l.seq) child = right;
      const below = heap[child];
      if (below === undefined || below.seq >= last.seq) break;
      heap[at] = below;
      at = child;
    }
    heap[at] = last;
  }
}
