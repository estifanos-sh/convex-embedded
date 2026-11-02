import { EmbeddedInvariantError } from "../../lib/error";
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Reader } from "../../lib/reader";
import { Writer } from "../../lib/writer";
import { Codec } from "../../sequence/v2/codec";
import { OrderPage } from "../../sequence/v2/order";
import { Key, type Page } from "../../sequence/v2/store";
import { ViewPage } from "../../sequence/v2/view";
import { Bytes } from "./bytes";
import type { Sealed } from "../../../../../docs/spec/fields/base.yaml";

export type Carried = readonly [Key, Uint8Array, Uint8Array];

/** {@link Sealed}: `u64(version) lp(tops) lp(lists) str(space) count (key ‖ digest ‖ lp(page))*` */
export class Framed {
  readonly #carried = new Map<string, Carried>();
  readonly #decoded = new Map<string, Page>();

  constructor(
    readonly version: number,
    readonly tops: Uint8Array,
    readonly lists: Uint8Array,
    readonly space: string,
    readonly pages: readonly Carried[],
  ) {
    for (const entry of pages) {
      if (this.#carried.has(entry[0].key))
        throw new EmbeddedInvariantError("sequencer: a frame names a page twice");
      this.#carried.set(entry[0].key, entry);
    }
  }

  static digest(this: void, page: Uint8Array): Uint8Array {
    return new Hasher(Domain.BASE_PAGE).fixed(Uint8Array.of(0)).bytes(page).finish();
  }

  static decode(this: void, frame: Uint8Array): Framed {
    const reader = new Reader(frame);
    const version = Codec.number(reader, "a frame's version");
    const tops = reader.bytes().slice();
    const lists = reader.bytes().slice();
    const space = reader.str();
    const pages: Carried[] = [];
    for (let count = reader.count(); count > 0; count--)
      pages.push([Key.read(reader), reader.take(32).slice(), reader.bytes().slice()]);
    reader.finish();
    return new Framed(version, tops, lists, space, pages);
  }

  encode(): Uint8Array {
    return Writer.encode((out) => {
      out.count(this.version);
      out.bytes(this.tops);
      out.bytes(this.lists);
      out.str(this.space);
      out.count(this.pages.length);
      for (const [key, digest, page] of this.pages) {
        key.write(out);
        out.raw(digest);
        out.bytes(page);
      }
    });
  }

  get(key: string): Page | undefined {
    const held = this.#decoded.get(key);
    if (held !== undefined) return held;
    const carried = this.#carried.get(key);
    if (carried === undefined) return undefined;
    const [at, digest, bytes] = carried;
    if (!Bytes.equal(Framed.digest(bytes), digest))
      throw new EmbeddedInvariantError("sequencer: a frame's page is not the one sealed");
    const page = at.position.tree === "order" ? OrderPage.decode(bytes) : ViewPage.decode(bytes);
    this.#decoded.set(key, page);
    return page;
  }

  get decoded(): ReadonlyMap<string, Page> {
    return this.#decoded;
  }
}
