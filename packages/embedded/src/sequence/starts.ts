/**
 * Each span's first id, ascending, with the leaf holding it: buckets of at most `BUCKET` keys, so
 * an insertion moves one bucket's keys, and a lookup is a search over the buckets' first keys and
 * then one bucket's.
 */
const BUCKET = 128;

interface Bucket {
  readonly keys: number[];
  readonly leaves: number[];
}

/** The first index in `sorted` whose value is above `value`. */
function above(sorted: readonly number[], value: number): number {
  let low = 0;
  let high = sorted.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((sorted[middle] as number) <= value) low = middle + 1;
    else high = middle;
  }
  return low;
}

export class Starts {
  readonly #buckets: Bucket[] = [];

  /** The bucket that holds, or would hold, `key`. */
  #bucket(key: number): number {
    const buckets = this.#buckets;
    let low = 0;
    let high = buckets.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (((buckets[middle] as Bucket).keys[0] as number) <= key) low = middle + 1;
      else high = middle;
    }
    return Math.max(0, low - 1);
  }

  /** Record that the span starting at `key` is in `leaf`. */
  set(key: number, leaf: number): void {
    const buckets = this.#buckets;
    const at = this.#bucket(key);
    const bucket = buckets[at];
    if (bucket === undefined) {
      buckets.push({ keys: [key], leaves: [leaf] });
      return;
    }
    const slot = above(bucket.keys, key);
    if (slot > 0 && bucket.keys[slot - 1] === key) {
      bucket.leaves[slot - 1] = leaf;
      return;
    }
    bucket.keys.splice(slot, 0, key);
    bucket.leaves.splice(slot, 0, leaf);
    if (bucket.keys.length > BUCKET * 2) {
      buckets.splice(at + 1, 0, {
        keys: bucket.keys.splice(BUCKET),
        leaves: bucket.leaves.splice(BUCKET),
      });
    }
  }

  /** The leaf of the last span starting at or before `key`. */
  floor(key: number): number | undefined {
    const bucket = this.#buckets[this.#bucket(key)];
    if (bucket === undefined) return undefined;
    const slot = above(bucket.keys, key);
    return slot === 0 ? undefined : bucket.leaves[slot - 1];
  }
}
