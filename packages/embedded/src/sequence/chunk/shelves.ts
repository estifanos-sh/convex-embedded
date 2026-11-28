/**
 * A keyed container's directory (`keyed.ts`): its chunks in name order, each found by the least
 * name it may hold (`Slots.least`).
 *
 * ```text
 * directory = uv(n) (u32(chunk) lp(first) u32(version) u32(entries))*
 * ```
 *
 * `crates/sequence/src/chunk/keyed.rs` is the same.
 */
import type { Reader } from "../../lib/reader";
import { Directory as Directories, type Edge, type Shelf as Chunked } from "./directory";
import type { Inc } from "./key";
import { Slots } from "./slots";

const names: Edge<Uint8Array, Uint8Array> = {
  order: Slots.order,
  write: (out, first) => out.bytes(first),
  read: (reader) => reader.bytes(),
};

export type Shelf = Chunked<Uint8Array>;

/** A keyed container's directory: its chunks in name Slots.order, the first holding every name below the
 * second's first. */
export class Directory extends Directories<Uint8Array, Uint8Array> {
  constructor(shelves: Shelf[] = []) {
    super(names, shelves);
  }

  /** An empty container's: one chunk, numbered `number`. */
  static empty(this: void, number: Inc): Directory {
    return new Directory([{ number, first: new Uint8Array(), version: 0, entries: 0 }]);
  }

  /** The chunk after `number`, if it holds names `prefix` opens. */
  after(number: Inc, prefix: Uint8Array): Inc | undefined {
    const shelf = this.next(number);
    return shelf !== undefined && Slots.opens(shelf.first, prefix) ? shelf.number : undefined;
  }

  clone(): Directory {
    return new Directory(this.copied());
  }

  static read(this: void, reader: Reader): Directory {
    return new Directory(Directories.shelved(reader, names));
  }
}
