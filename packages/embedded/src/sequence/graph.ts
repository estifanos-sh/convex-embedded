/**
 * The causal graph held in memory: every event's parents, stored as runs of events each standing
 * on the one before it. `History` walks it, or any other `Entries`, such as a store's.
 * `crates/sequence/src/graph.rs` is the same graph.
 */
import type { Entries, Entry } from "./history";

export class Graph implements Entries {
  readonly #entries: Entry[] = [];
  #heads: number[] = [];

  /** The next event's version. */
  get next(): number {
    return this.#entries.at(-1)?.end ?? 0;
  }

  get heads(): readonly number[] {
    return this.#heads;
  }

  /** Add `len` events, the first standing on `parents`; answers the first's version. */
  add(len: number, parents: readonly number[]): number {
    const start = this.next;
    const end = start + len;
    const last = this.#entries.at(-1);
    if (
      last !== undefined &&
      parents.length === 1 &&
      parents[0] === start - 1 &&
      last.end === start
    )
      last.end = end;
    else this.#entries.push({ start, end, parents: [...parents] });
    this.#heads = this.#heads.filter((head) => !parents.includes(head));
    this.#heads.push(end - 1);
    this.#heads.sort((a, b) => a - b);
    return start;
  }

  entry(version: number): Entry {
    const entries = this.#entries;
    let low = 0;
    let high = entries.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((entries[middle] as Entry).end <= version) low = middle + 1;
      else high = middle;
    }
    return entries[Math.min(low, entries.length - 1)] as Entry;
  }
}
