/**
 * A sorted set its clones share: its keys in sorted buckets of at most `2 * BUCKET`, the buckets in
 * a `Dir`, so a clone costs a count and a write copies one bucket and the path to it.
 * `crates/sequence/src/shared.rs` `Sorted` is the same.
 */
import { Dir } from "./dir";

const BUCKET = 64;

interface Bucket<K> {
  readonly keys: K[];
  /** The set that may change it in place. */
  readonly owner: object;
}

export class Sorted<K> {
  #buckets = new Dir<Bucket<K>>();
  #owner: object = {};

  /** Every index `compare` is handed lies in a bucket: `undefined` reaches it only as a key. */
  constructor(private readonly compare: (a: K | undefined, b: K | undefined) => number) {}

  /** The bucket that holds, or would hold, `key`. */
  #bucket(key: K): number {
    return Math.max(
      0,
      this.#buckets.partition((bucket) => this.compare(bucket.keys[0], key) <= 0) - 1,
    );
  }

  /** Where `key` stands, or would, in `keys`. */
  #find(keys: readonly K[], key: K): number {
    let low = 0;
    let high = keys.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (this.compare(keys[middle], key) < 0) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #holds(keys: readonly K[], slot: number, key: K): boolean {
    return slot < keys.length && this.compare(keys[slot], key) === 0;
  }

  /** Bucket `at` to change: copied first when a clone may still read it. */
  #own(at: number): K[] {
    const bucket = this.#buckets.at(at);
    if (bucket.owner === this.#owner) return bucket.keys;
    const own = { keys: [...bucket.keys], owner: this.#owner };
    this.#buckets.set(at, own);
    return own.keys;
  }

  add(key: K): void {
    const at = this.#bucket(key);
    const held = this.#buckets.peek(at);
    if (held === undefined) {
      this.#buckets.push({ keys: [key], owner: this.#owner });
      return;
    }
    const slot = this.#find(held.keys, key);
    if (this.#holds(held.keys, slot, key)) return;
    const keys = this.#own(at);
    keys.splice(slot, 0, key);
    if (keys.length > 2 * BUCKET)
      this.#buckets.insert(at + 1, { keys: keys.splice(BUCKET), owner: this.#owner });
  }

  has(key: K): boolean {
    const held = this.#buckets.peek(this.#bucket(key));
    return held !== undefined && this.#holds(held.keys, this.#find(held.keys, key), key);
  }

  delete(key: K): void {
    const at = this.#bucket(key);
    const held = this.#buckets.peek(at);
    if (held === undefined) return;
    const slot = this.#find(held.keys, key);
    if (!this.#holds(held.keys, slot, key)) return;
    if (held.keys.length === 1) this.#buckets.remove(at);
    else this.#own(at).splice(slot, 1);
  }

  /** The keys at or after `key`, in order. */
  *from(key: K): Generator<K> {
    let at = this.#bucket(key);
    let held = this.#buckets.peek(at);
    let slot = held === undefined ? 0 : this.#find(held.keys, key);
    while (held !== undefined) {
      yield* held.keys.slice(slot);
      slot = 0;
      at += 1;
      held = this.#buckets.peek(at);
    }
  }

  get first(): K | undefined {
    return this.#buckets.peek(0)?.keys[0];
  }

  /** Every key, in order. */
  values(): K[] {
    const out: K[] = [];
    for (const bucket of this.#buckets.values()) out.push(...bucket.keys);
    return out;
  }

  /** The same set, its buckets shared until either changes them. */
  clone(): Sorted<K> {
    const out = new Sorted(this.compare);
    out.#buckets = this.#buckets.clone();
    this.#owner = {};
    return out;
  }
}
