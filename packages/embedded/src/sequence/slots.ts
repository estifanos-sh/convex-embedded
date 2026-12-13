import { EmbeddedInvariantError } from "../lib/error";
import { Dir } from "./dir";
import { missing } from "./missing";

const CHUNK = 64;

interface Chunk<T> {
  readonly items: T[];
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
    return this.#chunks.at(Math.floor(at / CHUNK)).items[at % CHUNK] ?? missing();
  }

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

  push(value: T): number {
    const at = this.#length;
    if (at % CHUNK === 0) this.#chunks.push({ items: [value], owner: this.#owner });
    else this.#own(Math.floor(at / CHUNK)).push(value);
    this.#length += 1;
    return at;
  }

  clone(): Slots<T> {
    const out = new Slots<T>();
    out.#chunks = this.#chunks.clone();
    out.#length = this.#length;
    this.#owner = {};
    return out;
  }
}
