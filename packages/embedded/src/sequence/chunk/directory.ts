/**
 * A chunked container's directory: its chunks in the order of the least name each may hold, the
 * first holding every name below the second's first, and each chunk's place in that order by its
 * number. The id index of a list (`items.ts`) and a keyed container (`keyed.ts`) are one of these
 * over their own names. `crates/sequence/src/chunk/directory.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";

/** How a directory orders, writes and reads the first name of a chunk: `F` as it holds it, `N` as
 * a lookup names it. */
export interface Edge<F, N> {
  order(first: F, name: N): number;
  write(out: Bytes, first: F): void;
  read(reader: Reader): F;
}

/** One chunk as the directory names it: its number, the least name it may hold, the fold that last
 * wrote it and its entries. */
export interface Shelf<F> {
  readonly number: Inc;
  readonly first: F;
  version: number;
  entries: number;
}

const unshelved = (): never => {
  throw new EmbeddedInvariantError("sequence: a directory holds no chunk");
};

export class Directory<F, N> {
  readonly #ranks = new Map<Inc, number>();

  constructor(
    readonly edge: Edge<F, N>,
    readonly shelves: Shelf<F>[] = [],
  ) {
    shelves.forEach((shelf, rank) => this.#ranks.set(shelf.number, rank));
  }

  /** The chunk that holds `name` if any does. */
  find(name: N): Inc {
    let [lo, hi] = [0, this.shelves.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const shelf = this.shelves[mid];
      if (shelf === undefined) break;
      if (this.edge.order(shelf.first, name) <= 0) lo = mid + 1;
      else hi = mid;
    }
    return (this.shelves[Math.max(lo - 1, 0)] ?? unshelved()).number;
  }

  shelf(number: Inc): Shelf<F> {
    return this.shelves[this.#ranks.get(number) ?? unshelved()] ?? unshelved();
  }

  /** The chunk after `number`, if one does. */
  next(number: Inc): Shelf<F> | undefined {
    const rank = this.#ranks.get(number);
    return rank === undefined ? undefined : this.shelves[rank + 1];
  }

  /** A chunk split after `number`, the new one holding names from `made`'s first. */
  seat(number: Inc, made: Shelf<F>): void {
    const at = (this.#ranks.get(number) ?? unshelved()) + 1;
    this.shelves.splice(at, 0, made);
    for (let rank = at; rank < this.shelves.length; rank++) {
      const shelf = this.shelves[rank];
      if (shelf !== undefined) this.#ranks.set(shelf.number, rank);
    }
  }

  protected copied(): Shelf<F>[] {
    return this.shelves.map((shelf) => ({ ...shelf }));
  }

  write(out: Bytes): void {
    out.count(this.shelves.length);
    for (const shelf of this.shelves) {
      out.u32(shelf.number);
      this.edge.write(out, shelf.first);
      out.u32(shelf.version);
      out.u32(shelf.entries);
    }
  }

  static shelved<F>(reader: Reader, edge: Edge<F, unknown>): Shelf<F>[] {
    const n = reader.count();
    const shelves: Shelf<F>[] = [];
    for (let at = 0; at < n; at++) {
      const number = reader.u32();
      const first = edge.read(reader);
      shelves.push({ number, first, version: reader.u32(), entries: reader.u32() });
    }
    return shelves;
  }
}
