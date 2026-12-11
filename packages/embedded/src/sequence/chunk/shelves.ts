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

export class Directory extends Directories<Uint8Array, Uint8Array> {
  constructor(shelves: Shelf[] = []) {
    super(names, shelves);
  }

  static empty(this: void, number: Inc): Directory {
    return new Directory([{ number, first: new Uint8Array(), version: 0, entries: 0 }]);
  }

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
