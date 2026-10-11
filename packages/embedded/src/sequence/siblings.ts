/**
 * The insertions placed under one left origin and right parent, in rank order: buckets of at most
 * `BUCKET` ids, as `Starts` keeps span starts, so an insertion moves one bucket's ids and a lookup
 * is a search over the buckets' first ids and then one bucket's.
 */
import type { Events } from "./source";

const BUCKET = 128;

export class Siblings {
  readonly #buckets: number[][] = [];

  /** How many of `sorted` rank before `id`. */
  static #below<C>(log: Events<C>, sorted: readonly number[], id: number): number {
    let low = 0;
    let high = sorted.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (log.ranksBefore(sorted[middle] as number, id)) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  /** The bucket that holds, or would hold, `id`. */
  #bucket<C>(log: Events<C>, id: number): number {
    const buckets = this.#buckets;
    let low = 0;
    let high = buckets.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (log.ranksBefore((buckets[middle] as number[])[0] as number, id)) low = middle + 1;
      else high = middle;
    }
    return Math.max(0, low - 1);
  }

  add<C>(log: Events<C>, id: number): void {
    const buckets = this.#buckets;
    const at = this.#bucket(log, id);
    const bucket = buckets[at];
    if (bucket === undefined) {
      buckets.push([id]);
      return;
    }
    bucket.splice(Siblings.#below(log, bucket, id), 0, id);
    if (bucket.length > BUCKET * 2) buckets.splice(at + 1, 0, bucket.splice(BUCKET));
  }

  /** The last id ranking before `id`. */
  floor<C>(log: Events<C>, id: number): number | undefined {
    const bucket = this.#buckets[this.#bucket(log, id)];
    if (bucket === undefined) return undefined;
    const slot = Siblings.#below(log, bucket, id);
    return slot === 0 ? undefined : bucket[slot - 1];
  }
}
