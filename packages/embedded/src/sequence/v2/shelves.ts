/**
 * A string-keyed map its clones share: its entries in shelves by a hash of the key, each copied
 * before a version that shares it writes it, so a clone costs a count and a write copies one
 * shelf.
 */
const SHELVES = 64;

interface Shelf<V> {
  readonly entries: Map<string, V>;
  /** The map that may change it in place. */
  readonly owner: object;
}

export class Shelves<V> {
  #shelves: Shelf<V>[] = [];
  #owner: object = {};
  /** Whether a clone shares the shelf array, so a write copies it first. */
  #shared = false;

  static #at(this: void, key: string): number {
    let hash = 0;
    for (let at = 0; at < key.length; at++) hash = (hash * 31 + key.charCodeAt(at)) >>> 0;
    return hash % SHELVES;
  }

  get(key: string): V | undefined {
    return this.#shelves[Shelves.#at(key)]?.entries.get(key);
  }

  #own(key: string): Map<string, V> {
    if (this.#shared) {
      this.#shelves = [...this.#shelves];
      this.#shared = false;
    }
    const at = Shelves.#at(key);
    const shelf = this.#shelves[at];
    if (shelf?.owner === this.#owner) return shelf.entries;
    const own = { entries: new Map(shelf?.entries), owner: this.#owner };
    this.#shelves[at] = own;
    return own.entries;
  }

  set(key: string, value: V): void {
    this.#own(key).set(key, value);
  }

  delete(key: string): void {
    if (this.get(key) !== undefined) this.#own(key).delete(key);
  }

  /** The same map, its shelves shared until either changes them. */
  clone(): Shelves<V> {
    const out = new Shelves<V>();
    out.#shelves = this.#shelves;
    out.#shared = true;
    this.#shared = true;
    this.#owner = {};
    return out;
  }
}
