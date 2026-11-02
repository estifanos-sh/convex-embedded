import { Reader } from "../../lib/reader";
import { Writer } from "../../lib/writer";
import { Codec } from "../../sequence/v2/codec";
import { Key } from "../../sequence/v2/store";

/** A frame (`Composite.read`): `u64(version) lp(tops) lp(lists) count (key ‖ lp(page))*`. */
export class Framed {
  constructor(
    readonly version: number,
    readonly tops: Uint8Array,
    readonly lists: Uint8Array,
    readonly pages: readonly (readonly [Key, Uint8Array])[],
  ) {}

  static decode(this: void, frame: Uint8Array): Framed {
    const reader = new Reader(frame);
    const version = Codec.number(reader, "a frame's version");
    const tops = reader.bytes().slice();
    const lists = reader.bytes().slice();
    const pages: (readonly [Key, Uint8Array])[] = [];
    for (let count = reader.count(); count > 0; count--)
      pages.push([Key.read(reader), reader.bytes().slice()]);
    reader.finish();
    return new Framed(version, tops, lists, pages);
  }

  encode(): Uint8Array {
    return Writer.encode((out) => {
      out.count(this.version);
      out.bytes(this.tops);
      out.bytes(this.lists);
      out.count(this.pages.length);
      for (const [key, page] of this.pages) {
        key.write(out);
        out.bytes(page);
      }
    });
  }
}
