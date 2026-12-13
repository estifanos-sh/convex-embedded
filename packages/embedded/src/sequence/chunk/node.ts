import { ItemId } from "./items";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { indexed } from "./names";

export class Node {
  constructor(public parent: ItemId | undefined) {}

  clone(): Node {
    return new Node(this.parent);
  }

  write(out: Bytes): void {
    out.bool(this.parent !== undefined);
    this.parent?.write(out, indexed());
  }

  static read(this: void, reader: Reader): Node {
    return new Node(reader.bool() ? ItemId.read(reader, indexed()) : undefined);
  }
}
