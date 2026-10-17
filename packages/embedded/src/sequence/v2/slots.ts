/**
 * A table its clones share: its slots in chunks, each copied before a version that shares it writes
 * it, so a clone costs a count and a write copies one chunk. `crates/sequence/src/shared.rs`
 * `Slots` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";

const CHUNK = 64;

interface Chunk<T> {
  readonly items: T[];
  /** The table that may change it in place. */
  readonly owner: object;
}

export class Slots<T> {
  #chunks: Chunk<T>[] = [];
  #length = 0;
  #owner: object = {};
  /** Whether a clone shares the chunk array, so a write copies it first. */
  #shared = false;

  get length(): number {
    return this.#length;
  }

  get(at: number): T {
    const chunk = this.#chunks[Math.floor(at / CHUNK)];
    if (chunk === undefined || at >= this.#length)
      throw new EmbeddedInvariantError("sequence: a slot past the table");
    return chunk.items[at % CHUNK] as T;
  }

  /** Slot `at`, or none past the table. */
  peek(at: number): T | undefined {
    return at < this.#length ? this.#chunks[Math.floor(at / CHUNK)]?.items[at % CHUNK] : undefined;
  }

  #array(): Chunk<T>[] {
    if (this.#shared) {
      this.#chunks = [...this.#chunks];
      this.#shared = false;
    }
    return this.#chunks;
  }

  #own(index: number): T[] {
    const chunks = this.#array();
    const chunk = chunks[index] as Chunk<T>;
    if (chunk.owner === this.#owner) return chunk.items;
    const own = { items: [...chunk.items], owner: this.#owner };
    chunks[index] = own;
    return own.items;
  }

  set(at: number, value: T): void {
    if (at >= this.#length) throw new EmbeddedInvariantError("sequence: a slot past the table");
    this.#own(Math.floor(at / CHUNK))[at % CHUNK] = value;
  }

  /** Append `value`; answers its index. */
  push(value: T): number {
    const at = this.#length;
    if (at % CHUNK === 0) this.#array().push({ items: [value], owner: this.#owner });
    else this.#own(Math.floor(at / CHUNK)).push(value);
    this.#length += 1;
    return at;
  }

  /** The same table, its chunks shared until either changes them. */
  clone(): Slots<T> {
    const out = new Slots<T>();
    out.#chunks = this.#chunks;
    out.#length = this.#length;
    out.#shared = true;
    this.#shared = true;
    this.#owner = {};
    return out;
  }
}
