import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Writer } from "../../sequence/id";
import { Aliases } from "../../sequence/v2/aliases";
import { Codec } from "../../sequence/v2/codec";
import { Child, Order, OrderPage } from "../../sequence/v2/order";
import { Key } from "../../sequence/v2/store";
import { Lazy, Summary } from "../../sequence/v2/summary";
import { Text } from "../../sequence/v2/text";
import type { QueryCtx } from "../server";
import { Bytes as Buffers } from "./bytes";
import { Descent } from "./descent";
import { Folds } from "./folds";
import { Ids } from "./ids";
import { FRAME } from "./overlay";
import { Store } from "./store";
import { type Held, Tracks } from "./tracks";

/**
 * `B`'s order as a push's compile reads it (architecture v2 §2.1, `Branch.frame`): the version its
 * branch stands on, its top, the order pages the branch changed or read from its writer's fold
 * space (keyed at `FRAME`), its overrides and marks, and its aliases. Every other page is the version's or the
 * fold space's, read by its exact key as the compile asks for it, and an id no frame page holds is
 * found through `ids` at the version.
 */
export class Frame {
  constructor(
    readonly version: number,
    readonly top: Child | undefined,
    readonly pages: readonly OrderPage[],
    readonly held: Held,
    readonly aliases: Aliases,
  ) {}

  /** `u64(version) opt(key summary lazy) count lp(page)* lp(tracks) aliases`. */
  encode(): Uint8Array {
    return Bytes.encode((out) => {
      out.count(this.version);
      if (this.top === undefined) out.byte(0);
      else {
        out.byte(1);
        this.top.key.write(out);
        this.top.summary.write(out);
        this.top.lazy.write(out);
      }
      out.count(this.pages.length);
      for (const page of this.pages) out.bytes(page.encode());
      out.bytes(Buffers.of(Tracks.encode(this.held)));
      this.aliases.write(out);
    });
  }

  static decode(this: void, bytes: Uint8Array): Frame {
    const reader = new Reader(bytes);
    const version = Codec.number(reader, "a frame's version");
    const top =
      reader.tag(2) === 0
        ? undefined
        : new Child(Key.read(reader), Summary.read(reader), Lazy.read(reader));
    const count = reader.count();
    const pages: OrderPage[] = [];
    for (let at = 0; at < count; at++) pages.push(OrderPage.decode(reader.bytes().slice()));
    const held = Tracks.decode(Buffers.buffer(reader.bytes()));
    const aliases = Aliases.read(reader);
    reader.finish();
    return new Frame(version, top, pages, held, aliases);
  }

  /** The empty order's: no top, no pages. */
  static empty(this: void): Uint8Array {
    return new Frame(0, undefined, [], { overrides: [], marks: [] }, Aliases.empty).encode();
  }

  /**
   * The text the frame names, `writer`'s, its order descended into: the frame's own pages and the
   * ones it names in the writer's fold space loaded from the top down (no `ids` row names what
   * they hold), every other read through the version as a step asks for it.
   */
  async open<D extends QueryCtx["db"]>(
    db: D,
    field: string,
    writer: Writer,
    rich: boolean,
  ): Promise<Descent<D>> {
    const ids = new Ids(db, field, this.version);
    const store = new Store(db, field, Folds.space(writer), this.version, "");
    const text = rich ? Text.rich(0, ids) : new Text(0, ids);
    text.order = Order.open(0, this.top, ids);
    text.order.aliases = this.aliases;
    text.overrides = [...this.held.overrides];
    text.marks = [...this.held.marks];
    const own = new Map(this.pages.map((page) => [new Key(page.position, FRAME).key, page]));
    const stack = this.top === undefined ? [] : [this.top.key];
    for (;;) {
      const key = stack.pop();
      if (key === undefined) break;
      const page =
        own.get(key.key) ?? (key.version > this.version ? await store.fetch(key) : undefined);
      if (page === undefined) continue;
      text.load(page, key);
      stack.push(...Store.children(page));
    }
    return new Descent(store, ids, text);
  }
}
