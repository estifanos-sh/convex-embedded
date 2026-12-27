import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";
import { point } from "../point";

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
    const lo = point(this.shelves, (shelf) => this.edge.order(shelf.first, name) <= 0);
    return (this.shelves[Math.max(lo - 1, 0)] ?? unshelved()).number;
  }

  clone(): Directory<F, N> {
    return new Directory(
      this.edge,
      this.shelves.map((shelf) => ({ ...shelf })),
    );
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

  static read<F, N>(this: void, reader: Reader, edge: Edge<F, N>): Directory<F, N> {
    const n = reader.count();
    const shelves: Shelf<F>[] = [];
    for (let at = 0; at < n; at++) {
      const number = reader.u32();
      const first = edge.read(reader);
      shelves.push({ number, first, version: reader.u32(), entries: reader.u32() });
    }
    return new Directory(edge, shelves);
  }
}
