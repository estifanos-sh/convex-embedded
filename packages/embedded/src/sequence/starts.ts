/**
 * Each span's first id, ascending, with the leaf holding it: buckets of at most `BUCKET` keys, so
 * an insertion moves one bucket's keys, and a lookup is a search over the buckets' first keys and
 * then one bucket's. A clone shares the buckets, in a `Dir`, and either copies a bucket and the
 * path to it before it changes it. `crates/sequence/src/shared.rs` `Sorted` is the same.
 */
import { Dir } from "./dir";

const BUCKET = 128;

interface Bucket {
  readonly keys: number[];
  readonly leaves: number[];
  /** The index that may change it in place. */
  readonly owner: object;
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
  #buckets = new Dir<Bucket>();
  #owner: object = {};

  /** Bucket `at` to change: copied first when a clone may still read it. */
  #own(at: number): Bucket {
    const bucket = this.#buckets.at(at);
    if (bucket.owner === this.#owner) return bucket;
    const own = { keys: [...bucket.keys], leaves: [...bucket.leaves], owner: this.#owner };
    this.#buckets.set(at, own);
    return own;
  }

  /** The bucket that holds, or would hold, `key`. */
  #bucket(key: number): number {
    return Math.max(0, this.#buckets.partition((bucket) => (bucket.keys[0] as number) <= key) - 1);
  }

  /** Record that the span starting at `key` is in `leaf`. */
  set(key: number, leaf: number): void {
    const at = this.#bucket(key);
    const held = this.#buckets.peek(at);
    if (held === undefined) {
      this.#buckets.push({ keys: [key], leaves: [leaf], owner: this.#owner });
      return;
    }
    const slot = above(held.keys, key);
    if (slot > 0 && held.keys[slot - 1] === key) {
      if (held.leaves[slot - 1] !== leaf) this.#own(at).leaves[slot - 1] = leaf;
      return;
    }
    const bucket = this.#own(at);
    bucket.keys.splice(slot, 0, key);
    bucket.leaves.splice(slot, 0, leaf);
    if (bucket.keys.length > BUCKET * 2) {
      this.#buckets.insert(at + 1, {
        keys: bucket.keys.splice(BUCKET),
        leaves: bucket.leaves.splice(BUCKET),
        owner: this.#owner,
      });
    }
  }

  /** File every key in `from..=last` under `leaf`, and `from` itself. */
  refile(from: number, last: number, leaf: number): void {
    for (let at = this.#bucket(from); at < this.#buckets.length; at++) {
      const held = this.#buckets.at(at);
      if ((held.keys[0] as number) > last) break;
      const low = above(held.keys, from - 1);
      const high = above(held.keys, last);
      let moves = false;
      for (let slot = low; slot < high; slot++) if (held.leaves[slot] !== leaf) moves = true;
      if (!moves) continue;
      const bucket = this.#own(at);
      for (let slot = low; slot < high; slot++) bucket.leaves[slot] = leaf;
    }
    this.set(from, leaf);
  }

  /** Forget every key in `from..=last`. */
  unfile(from: number, last: number): void {
    let at = this.#bucket(from);
    while (at < this.#buckets.length) {
      const held = this.#buckets.at(at);
      if ((held.keys[0] as number) > last) break;
      const low = above(held.keys, from - 1);
      const high = above(held.keys, last);
      if (high <= low) {
        at += 1;
        continue;
      }
      if (high - low === held.keys.length) {
        this.#buckets.remove(at);
        continue;
      }
      const bucket = this.#own(at);
      bucket.keys.splice(low, high - low);
      bucket.leaves.splice(low, high - low);
      at += 1;
    }
  }

  /** The same index, its buckets shared until either changes them. */
  clone(): Starts {
    const out = new Starts();
    out.#buckets = this.#buckets.clone();
    this.#owner = {};
    return out;
  }

  /** The last key at or before `key`. */
  below(key: number): number | undefined {
    const bucket = this.#buckets.peek(this.#bucket(key));
    if (bucket === undefined) return undefined;
    const slot = above(bucket.keys, key);
    return slot === 0 ? undefined : bucket.keys[slot - 1];
  }

  /** Whether it holds no key. */
  get empty(): boolean {
    return this.#buckets.length === 0;
  }

  /** Every key, in order. */
  keys(): number[] {
    const out: number[] = [];
    for (const bucket of this.#buckets.values()) out.push(...bucket.keys);
    return out;
  }

  /** The leaf of the last span starting at or before `key`. */
  floor(key: number): number | undefined {
    const bucket = this.#buckets.peek(this.#bucket(key));
    if (bucket === undefined) return undefined;
    const slot = above(bucket.keys, key);
    return slot === 0 ? undefined : bucket.leaves[slot - 1];
  }
}
