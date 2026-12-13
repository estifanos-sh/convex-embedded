import { Dir } from "./dir";
import { missing } from "./missing";

const BUCKET = 128;

interface Bucket {
  readonly keys: number[];
  readonly leaves: number[];
  readonly owner: object;
}

function above(sorted: readonly number[], value: number): number {
  let low = 0;
  let high = sorted.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((sorted[middle] ?? missing()) <= value) low = middle + 1;
    else high = middle;
  }
  return low;
}

export class Starts {
  #buckets = new Dir<Bucket>();
  #owner: object = {};

  #own(at: number): Bucket {
    const bucket = this.#buckets.at(at);
    if (bucket.owner === this.#owner) return bucket;
    const own = { keys: [...bucket.keys], leaves: [...bucket.leaves], owner: this.#owner };
    this.#buckets.set(at, own);
    return own;
  }

  #bucket(key: number): number {
    return Math.max(
      0,
      this.#buckets.partition((bucket) => (bucket.keys[0] ?? missing()) <= key) - 1,
    );
  }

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

  refile(from: number, last: number, leaf: number): void {
    for (let at = this.#bucket(from); at < this.#buckets.length; at++) {
      const held = this.#buckets.at(at);
      if ((held.keys[0] ?? missing()) > last) break;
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

  unfile(from: number, last: number): void {
    let at = this.#bucket(from);
    while (at < this.#buckets.length) {
      const held = this.#buckets.at(at);
      if ((held.keys[0] ?? missing()) > last) break;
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

  clone(): Starts {
    const out = new Starts();
    out.#buckets = this.#buckets.clone();
    this.#owner = {};
    return out;
  }

  below(key: number): number | undefined {
    const bucket = this.#buckets.peek(this.#bucket(key));
    if (bucket === undefined) return undefined;
    const slot = above(bucket.keys, key);
    return slot === 0 ? undefined : bucket.keys[slot - 1];
  }

  get empty(): boolean {
    return this.#buckets.length === 0;
  }

  keys(): number[] {
    const out: number[] = [];
    for (const bucket of this.#buckets.values()) out.push(...bucket.keys);
    return out;
  }

  floor(key: number): number | undefined {
    const bucket = this.#buckets.peek(this.#bucket(key));
    if (bucket === undefined) return undefined;
    const slot = above(bucket.keys, key);
    return slot === 0 ? undefined : bucket.leaves[slot - 1];
  }
}
