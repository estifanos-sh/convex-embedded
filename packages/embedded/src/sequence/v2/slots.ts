/**
 * A table its clones share: its slots in chunks, each copied before a version that shares it writes
 * it, the chunks in a `Dir`, so a clone costs a count and a write copies one chunk and the path to
 * it. `crates/sequence/src/shared.rs` `Slots` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Dir } from "../dir";

const CHUNK = 64;

interface Chunk<T> {
  readonly items: T[];
  /** The table that may change it in place. */
  readonly owner: object;
}

export class Slots<T> {
  #chunks = new Dir<Chunk<T>>();
  #length = 0;
  #owner: object = {};

  get length(): number {
    return this.#length;
  }

  get(at: number): T {
    if (at >= this.#length) throw new EmbeddedInvariantError("sequence: a slot past the table");
    return this.#chunks.at(Math.floor(at / CHUNK)).items[at % CHUNK] as T;
  }

  /** Slot `at`, or none past the table. */
  peek(at: number): T | undefined {
    return at < this.#length
      ? this.#chunks.peek(Math.floor(at / CHUNK))?.items[at % CHUNK]
      : undefined;
  }

  #own(index: number): T[] {
    const chunk = this.#chunks.at(index);
    if (chunk.owner === this.#owner) return chunk.items;
    const own = { items: [...chunk.items], owner: this.#owner };
    this.#chunks.set(index, own);
    return own.items;
  }

  set(at: number, value: T): void {
    if (at >= this.#length) throw new EmbeddedInvariantError("sequence: a slot past the table");
    this.#own(Math.floor(at / CHUNK))[at % CHUNK] = value;
  }

  /** Append `value`; answers its index. */
  push(value: T): number {
    const at = this.#length;
    if (at % CHUNK === 0) this.#chunks.push({ items: [value], owner: this.#owner });
    else this.#own(Math.floor(at / CHUNK)).push(value);
    this.#length += 1;
    return at;
  }

  /** The same table, its chunks shared until either changes them. */
  clone(): Slots<T> {
    const out = new Slots<T>();
    out.#chunks = this.#chunks.clone();
    out.#length = this.#length;
    this.#owner = {};
    return out;
  }
}
