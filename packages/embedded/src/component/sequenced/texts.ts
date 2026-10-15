import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Reader } from "../../lib/reader";
import { Writer as Bytes2 } from "../../lib/writer";
import { Digest } from "../../sequence/digest";
import { ID } from "../../sequence/id";
import { OrderPage } from "../../sequence/v2/order";
import { Extra } from "../../sequence/v2/run";
import { Key, type Page, Position } from "../../sequence/v2/store";
import type { Roots as Tops } from "../../sequence/v2/text";
import { type Item, type Leaf, ViewPage } from "../../sequence/v2/view";
import type { QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Store } from "./store";

const decoder = new TextDecoder();

/**
 * A text's version as a hosted read, a snapshot and the field's counts read it (architecture v2
 * §3.2, §5.2): its value from its view's leaves, its root from its view's top, and its pages.
 */
export class Texts {
  /** The text's root, `H(root, 0x01 ‖ tree(L))`, from its view's top item. */
  static root(this: void, roots: Tops): Uint8Array {
    const view = roots.view;
    if (view?.digest === undefined) return Digest.text(undefined);
    const level = view.node.kind === "page" ? view.node.key.position.level : 0;
    return Digest.text({ id: view.digest, level });
  }

  /** A view leaf's scalars: `0x01 ‖ first ‖ u16be(n) ‖ lp(utf8)`. */
  static leaf(this: void, leaf: Leaf): string {
    return decoder.decode(leaf.bytes.subarray(ID + 7));
  }

  /**
   * The head's value, read as a hosted read reads it: the top item, and every page below it from
   * one index range, the head's live view rows.
   */
  static async value(this: void, db: QueryCtx["db"], field: string, roots: Tops): Promise<string> {
    const top = roots.view;
    if (top === undefined) return "";
    const pages = new Map<string, ViewPage>();
    if (top.node.kind === "page")
      for await (const row of db
        .query("viewPages")
        .withIndex("by_field_and_space_and_until", (q) =>
          q.eq("field", field).eq("space", "").eq("until", undefined),
        ))
        pages.set(
          new Key(Texts.#position(row.position), row.from).key,
          ViewPage.decode(Bytes.of(row.data)),
        );
    let out = "";
    const stack: Item[] = [top];
    for (;;) {
      const item = stack.pop();
      if (item === undefined) return out;
      const node = item.node;
      if (node.kind === "leaf") out += Texts.leaf(node.leaf);
      else {
        const page = pages.get(node.key.key);
        if (page === undefined)
          throw new EmbeddedInvariantError(`sequencer: the head's view page ${node.key.key}`);
        for (let at = page.items.length - 1; at >= 0; at--) stack.push(page.items[at] as Item);
      }
    }
  }

  static #position(this: void, bytes: ArrayBuffer): Position {
    const reader = new Reader(Bytes.of(bytes));
    const position = Position.read(reader);
    reader.finish();
    return position;
  }

  /**
   * One answer page of a snapshot of the version `roots` at `seq`, from its `after`-th node: its
   * order and view pages in depth-first order, at most `snapshotPages` of them and stopping past
   * `snapshotBytes`, each `key ‖ page`. An order page keeps only the overrides and FIX 4 marks the
   * writer `writer` (hex) authored (its own, its Heads'): nothing another writer authored is
   * disclosed (§3.5).
   */
  static async snapshot(
    this: void,
    db: QueryCtx["db"],
    field: string,
    seq: number,
    roots: Tops,
    writer: string,
    after: number,
  ): Promise<{ pages: Uint8Array[]; next: number; done: boolean }> {
    const store = new Store(db, field, "", seq);
    await store.gather("", seq);
    const keys: Key[] = [];
    const stack = Store.tops(roots).reverse();
    for (;;) {
      const key = stack.pop();
      if (key === undefined) break;
      keys.push(key);
      if (key.position.level > 0) {
        const children = Store.children(await store.fetch(key));
        for (let at = children.length - 1; at >= 0; at--) stack.push(children[at] as Key);
      }
    }
    const pages: Uint8Array[] = [];
    let bytes = 0;
    let next = after;
    while (
      next < keys.length &&
      pages.length < LIMITS.snapshotPages &&
      bytes < LIMITS.snapshotBytes
    ) {
      const key = keys[next] as Key;
      const page = Texts.#own(await store.fetch(key), writer);
      const encoded = Bytes2.encode((out) => {
        key.write(out);
        out.raw(page.encode());
      });
      pages.push(encoded);
      bytes += encoded.length;
      next += 1;
    }
    return { pages, next, done: next >= keys.length };
  }

  /** An order page with only `writer`'s overrides and marks; any other page as it stands. */
  static #own(this: void, page: Page, writer: string): Page {
    if (page.tree !== "order" || page.body.kind !== "leaf") return page;
    const runs = page.body.runs.map((held) => {
      const extra = held.extra;
      if (extra === undefined) return held;
      const own = held.author.hex === writer;
      const authored = extra.authored.filter(([author]) => author.hex === writer);
      if (own && authored.length === extra.authored.length) return held;
      const run = held.clone();
      run.extra = new Extra(
        extra.item,
        own ? extra.under : undefined,
        extra.retracted,
        authored,
        extra.owner,
      );
      run.settle();
      return run;
    });
    return new OrderPage(page.position, page.parent, { kind: "leaf", runs });
  }
}
