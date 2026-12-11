import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";
import type { Seats } from "./seats";

export interface Edge<F, N> {
  order(first: F, name: N): number;
  write(out: Bytes, first: F): void;
  read(reader: Reader): F;
}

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

  next(number: Inc): Shelf<F> | undefined {
    const rank = this.#ranks.get(number);
    return rank === undefined ? undefined : this.shelves[rank + 1];
  }

  seat(seats: Seats<F>): void {
    const first = this.shelves.findIndex((shelf) => seats.after.has(shelf.number));
    if (first < 0) {
      if (seats.after.size === 0) return;
      unshelved();
    }
    const shelves: Shelf<F>[] = [];
    const stack: Shelf<F>[] = [];
    for (const each of this.shelves) {
      stack.push(each);
      for (let shelf = stack.pop(); shelf !== undefined; shelf = stack.pop()) {
        for (const number of seats.after.get(shelf.number) ?? []) {
          stack.push(seats.made.get(number) ?? unshelved());
          seats.made.delete(number);
        }
        seats.after.delete(shelf.number);
        shelves.push(shelf);
      }
    }
    this.shelves.length = 0;
    for (const shelf of shelves) this.shelves.push(shelf);
    if (seats.after.size > 0 || seats.made.size > 0) unshelved();
    for (let rank = first; rank < this.shelves.length; rank++) {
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
