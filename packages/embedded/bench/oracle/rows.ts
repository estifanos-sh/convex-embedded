/**
 * One table's documents at one version, persistent: a write returns a new table that shares every
 * node off the written key's path with the old, so a history of versions costs what its commits
 * wrote, never a copy of each table a commit touched (principles.Cost). A hash array mapped trie of
 * fan 32; iteration is a `Map`'s, insertion order, a key set again keeping its place. Each index a
 * read ordered the table by is kept beside it ({@link ordered}), each write updating it.
 */
import { Ordered, type Walked } from "./ordered";

const BITS = 5;
const FAN = 1 << BITS;
const DEPTH = 32;

type Entry<V> = {
  readonly kind: "entry";
  readonly key: string;
  readonly hash: number;
  readonly seq: number;
  readonly value: V;
};
type Node<V> =
  | { readonly kind: "branch"; readonly bitmap: number; readonly slots: readonly Slot<V>[] }
  | { readonly kind: "bucket"; readonly entries: readonly Entry<V>[] };
type Slot<V> = Entry<V> | Node<V>;

export class Rows<V> {
  readonly #root: Node<V> | undefined;
  readonly #next: number;
  /** The orders reads asked of this table, by name, built once and carried by every write. */
  readonly #orders: Map<string, Ordered<V>>;

  constructor(
    root?: Node<V>,
    readonly size = 0,
    next = 0,
    orders = new Map<string, Ordered<V>>(),
  ) {
    this.#root = root;
    this.#next = next;
    this.#orders = orders;
  }

  /** The table in the order `name`, which `compare` decides: built at its first read, each row it
   * visits counted in `walked`, then kept. */
  ordered(name: string, compare: (a: V, b: V) => number, walked: Walked): Ordered<V> {
    const held = this.#orders.get(name);
    if (held !== undefined) return held;
    walked.looked += this.size;
    let built = new Ordered(compare);
    for (const [key, value] of this.entries()) built = built.with(key, value);
    this.#orders.set(name, built);
    return built;
  }

  /** The table with `key` out of every order, its value still the one it was filed under. */
  unfiled(key: string): Rows<V> {
    const value = this.get(key);
    if (value === undefined) return this;
    return new Rows(this.#root, this.size, this.#next, this.#reordered(key, value, undefined));
  }

  /** The table with `key` filed in every order where its value now stands. */
  filed(key: string): Rows<V> {
    const value = this.get(key);
    if (value === undefined) return this;
    return new Rows(this.#root, this.size, this.#next, this.#reordered(key, undefined, value));
  }

  /** Each order with `key` moved from `before` to `after`, either absent. */
  #reordered(key: string, before: V | undefined, after: V | undefined): Map<string, Ordered<V>> {
    const orders = new Map<string, Ordered<V>>();
    for (const [name, order] of this.#orders) {
      const cut = before === undefined ? order : order.without(key, before);
      orders.set(name, after === undefined ? cut : cut.with(key, after));
    }
    return orders;
  }

  get(key: string): V | undefined {
    return this.#entry(key)?.value;
  }

  has(key: string): boolean {
    return this.#entry(key) !== undefined;
  }

  /** The table with `key` holding `value`, in `key`'s place when it held one. */
  with(key: string, value: V): Rows<V> {
    const hash = Rows.#hash(key);
    const held = this.#entry(key);
    const entry: Entry<V> = { kind: "entry", key, hash, seq: held?.seq ?? this.#next, value };
    const root =
      this.#root === undefined
        ? Rows.#joined(0, entry, undefined)
        : Rows.#put(this.#root, entry, 0);
    const orders = this.#reordered(key, held?.value, value);
    return held === undefined
      ? new Rows(root, this.size + 1, this.#next + 1, orders)
      : new Rows(root, this.size, this.#next, orders);
  }

  /** The table without `key`. */
  without(key: string): Rows<V> {
    const held = this.#entry(key);
    if (this.#root === undefined || held === undefined) return this;
    return new Rows(
      Rows.#cut(this.#root, Rows.#hash(key), key, 0),
      this.size - 1,
      this.#next,
      this.#reordered(key, held.value, undefined),
    );
  }

  *values(): IterableIterator<V> {
    for (const entry of this.#ordered()) yield entry.value;
  }

  *keys(): IterableIterator<string> {
    for (const entry of this.#ordered()) yield entry.key;
  }

  *entries(): IterableIterator<[string, V]> {
    for (const entry of this.#ordered()) yield [entry.key, entry.value];
  }

  #ordered(): Entry<V>[] {
    const out: Entry<V>[] = [];
    if (this.#root !== undefined) Rows.#gather(this.#root, out);
    return out.sort((a, b) => a.seq - b.seq);
  }

  static #gather<V>(node: Node<V>, out: Entry<V>[]): void {
    if (node.kind === "bucket") out.push(...node.entries);
    else
      for (const slot of node.slots)
        if (slot.kind === "entry") out.push(slot);
        else Rows.#gather(slot, out);
  }

  #entry(key: string): Entry<V> | undefined {
    const hash = Rows.#hash(key);
    let node = this.#root;
    for (let shift = 0; node !== undefined; shift += BITS) {
      if (node.kind === "bucket") return node.entries.find((each) => each.key === key);
      const bit = Rows.#bit(hash, shift);
      if ((node.bitmap & bit) === 0) return undefined;
      const slot = node.slots[Rows.#index(node.bitmap, bit)];
      if (slot === undefined || slot.kind === "entry") return slot?.key === key ? slot : undefined;
      node = slot;
    }
    return undefined;
  }

  static #put<V>(node: Node<V>, entry: Entry<V>, shift: number): Node<V> {
    if (node.kind === "bucket")
      return {
        kind: "bucket",
        entries: [...node.entries.filter((each) => each.key !== entry.key), entry],
      };
    const bit = Rows.#bit(entry.hash, shift);
    const at = Rows.#index(node.bitmap, bit);
    const slots = [...node.slots];
    const slot = slots[at];
    if ((node.bitmap & bit) === 0 || slot === undefined) {
      slots.splice(at, 0, entry);
      return { kind: "branch", bitmap: node.bitmap | bit, slots };
    }
    slots[at] =
      slot.kind !== "entry"
        ? Rows.#put(slot, entry, shift + BITS)
        : slot.key === entry.key
          ? entry
          : Rows.#joined(shift + BITS, slot, entry);
    return { kind: "branch", bitmap: node.bitmap, slots };
  }

  /** The node at `shift` holding `a`, and `b` when given. */
  static #joined<V>(shift: number, a: Entry<V>, b: Entry<V> | undefined): Node<V> {
    if (shift >= DEPTH) return { kind: "bucket", entries: b === undefined ? [a] : [a, b] };
    const left = Rows.#bit(a.hash, shift);
    if (b === undefined) return { kind: "branch", bitmap: left, slots: [a] };
    const right = Rows.#bit(b.hash, shift);
    if (left === right)
      return { kind: "branch", bitmap: left, slots: [Rows.#joined(shift + BITS, a, b)] };
    const ordered = left >>> 0 < right >>> 0 ? [a, b] : [b, a];
    return { kind: "branch", bitmap: left | right, slots: ordered };
  }

  static #cut<V>(node: Node<V>, hash: number, key: string, shift: number): Node<V> | undefined {
    if (node.kind === "bucket") {
      const entries = node.entries.filter((each) => each.key !== key);
      return entries.length === 0 ? undefined : { kind: "bucket", entries };
    }
    const bit = Rows.#bit(hash, shift);
    const at = Rows.#index(node.bitmap, bit);
    const slot = node.slots[at];
    if ((node.bitmap & bit) === 0 || slot === undefined) return node;
    if (slot.kind === "entry" && slot.key !== key) return node;
    const kept = slot.kind === "entry" ? undefined : Rows.#cut(slot, hash, key, shift + BITS);
    const slots = [...node.slots];
    if (kept !== undefined) {
      slots[at] = kept;
      return { kind: "branch", bitmap: node.bitmap, slots };
    }
    slots.splice(at, 1);
    return slots.length === 0 ? undefined : { kind: "branch", bitmap: node.bitmap & ~bit, slots };
  }

  static #bit(hash: number, shift: number): number {
    return 1 << ((hash >>> shift) & (FAN - 1));
  }

  static #index(bitmap: number, bit: number): number {
    let below = bitmap & (bit - 1);
    let count = 0;
    for (; below !== 0; below &= below - 1) count += 1;
    return count;
  }

  /** FNV-1a over the key's code units. */
  static #hash(key: string): number {
    let hash = 0x811c9dc5;
    for (let at = 0; at < key.length; at += 1)
      hash = Math.imul(hash ^ key.charCodeAt(at), 0x01000193);
    return hash >>> 0;
  }
}
