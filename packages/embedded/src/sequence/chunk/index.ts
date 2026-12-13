import { ItemId } from "./items";
import { Reader } from "../../lib/reader";
import { indexed } from "./names";
import { Directory, type Edge, type Shelf as Chunked } from "./directory";

const names: Edge<ItemId, ItemId> = {
  order: (first, id) => first.order(id),
  write: (out, first) => first.write(out, indexed()),
  read: (reader) => ItemId.read(reader, indexed()),
};

export type Shelf = Chunked<ItemId>;

export class Index extends Directory<ItemId, ItemId> {
  constructor(shelves: Shelf[] = []) {
    super(names, shelves);
  }

  clone(): Index {
    return new Index(this.copied());
  }

  static read(this: void, reader: Reader): Index {
    return new Index(Directory.shelved(reader, names));
  }
}
