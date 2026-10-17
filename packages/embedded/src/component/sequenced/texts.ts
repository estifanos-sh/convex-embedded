import type { Value } from "convex/values";
import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Reader } from "../../lib/reader";
import { Writer as Bytes2 } from "../../lib/writer";
import { ID } from "../../sequence/id";
import type { Aliases } from "../../sequence/v2/aliases";
import { OrderPage } from "../../sequence/v2/order";
import { decodeRoots } from "../../sequence/v2/roots";
import { Extra } from "../../sequence/v2/run";
import { Key, type Page, Pages } from "../../sequence/v2/store";
import { type Roots as Tops, Text } from "../../sequence/v2/text";
import { Hashes, type Item, type Leaf } from "../../sequence/v2/view";
import type { Kind } from "../../sequence/schema";
import type { QueryCtx } from "../server";
import { Branch } from "./branch";
import { Bytes } from "./bytes";
import { Ids } from "./ids";
import type { Shown } from "./rendered";
import { Store } from "./store";
import { Standing } from "./standing";

const decoder = new TextDecoder();

/** A page a snapshot walks to, with the aliases its order page is read through. */
export interface Walked {
  readonly key: Key;
  readonly aliases: Aliases;
}

/**
 * A text's version as a hosted read, a snapshot and the field's counts read it
 * (docs/laws/component.md): its value from its view's leaves, its root from its view's top, and its
 * pages.
 */
export class Texts {
  /** Which text a field of `kind` is, plain or rich, both on the v2 engine; none for another kind. */
  static of(this: void, kind: Kind | undefined): "text" | "rich" | undefined {
    if (kind === undefined || kind.kind === "text") return "text";
    return kind.kind === "rich" ? "rich" : undefined;
  }

  /**
   * The text's root from its tops' digests, reading no page: `H(root, 0x01 ‖ tree(L))`, or a rich
   * text's `H(root, 0x02 ‖ tree(L) ‖ tree(marks))`.
   */
  static root(this: void, roots: Tops, rich: boolean): Uint8Array {
    return Text.open(0, roots, [], [], rich).root(new Hashes());
  }

  /** The text `name` of a row as a hosted read renders it, at its head; nothing while it has none. */
  static async shown(
    this: void,
    db: QueryCtx["db"],
    table: string,
    rowId: string,
    name: string,
  ): Promise<Shown | undefined> {
    const head = await db
      .query("heads")
      .withIndex("by_table_and_rowid_and_name", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("name", name),
      )
      .unique();
    if (head?.roots === undefined) return undefined;
    const roots = decodeRoots(Bytes.of(head.roots));
    const rich = Texts.of(head.kind) === "rich";
    return {
      ref: head.field,
      seq: head.seq,
      value: await Texts.value(db, head.field, head.seq, roots, rich),
    };
  }

  /** A view leaf's scalars: `0x01 ‖ first ‖ u16be(n) ‖ lp(utf8)`. */
  static leaf(this: void, leaf: Leaf): string {
    return decoder.decode(leaf.bytes.subarray(ID + 7));
  }

  /**
   * The value of the version `roots` at `seq`, read as a hosted read reads it: its view's pages
   * from the top by their exact keys, a level of the tree at a time.
   */
  static async value(
    this: void,
    db: QueryCtx["db"],
    field: string,
    seq: number,
    roots: Tops,
    rich: boolean,
  ): Promise<Value> {
    const store = new Store(db, field, "", seq);
    // A rich text's marks render by the order's ranks: each mark's ends are found first, each
    // loading the order page it stands in and the path above it, so the text renders once.
    if (rich) {
      const descent = await Branch.open(
        store,
        roots,
        { overrides: [], marks: [] },
        true,
        new Ids(db, field, seq),
        new Standing(db, field, seq),
      );
      for (const id of descent.text.rich?.ends() ?? [])
        await descent.read((text) => text.order.locate(id));
      return descent.text.value();
    }
    const top = roots.view;
    if (top === undefined) return "";
    let level = Store.tops(roots).filter((key) => key.position.tree === "view");
    while (level.length > 0) {
      const pages = await Promise.all(level.map((key) => store.fetch(key)));
      level = pages.flatMap(Store.children);
    }
    let out = "";
    const stack: Item[] = [top];
    // A group's level-0 pages share one row, named once a page: the first expands every one.
    let expanded: string | undefined;
    for (;;) {
      const item = stack.pop();
      if (item === undefined) return out;
      const node = item.node;
      if (node.kind === "leaf") out += Texts.leaf(node.leaf);
      else if (node.key.key !== expanded) {
        expanded = node.key.key;
        const page = Pages.view(store.read(node.key));
        for (let at = page.items.length - 1; at >= 0; at--) stack.push(page.items[at] as Item);
      }
    }
  }

  /**
   * One answer page of a snapshot of the version at `seq` whose trees' tops are `tops`, from
   * `after`: its pages in depth-first order, at most `snapshotPages` of them and stopping past
   * `snapshotBytes`, each `key ‖ page`, and where the next answer goes on. An order page keeps only
   * the overrides and own-authored-delete marks the writer `writer` (hex) authored (its own, its
   * Heads', read through its container's aliases): nothing another writer authored is disclosed
   * (docs/laws/conflicts.md, Branches). The walk's place is the index it stands at in each list of
   * pages on its path down from `tops`, each list `below` the page before it, so an answer reads
   * the pages it returns and the path above the first, never the tree again.
   */
  static async snapshot(
    this: void,
    db: QueryCtx["db"],
    field: string,
    seq: number,
    tops: readonly Walked[],
    writer: string,
    after: Uint8Array,
    below: (above: Walked, page: Page) => Walked[] = Texts.below,
  ): Promise<{ pages: Uint8Array[]; next: Uint8Array; done: boolean }> {
    const store = new Store(db, field, "", seq);
    const path: number[] = [];
    const reader = new Reader(after);
    while (!reader.done) path.push(reader.u32());
    if (after.length === 0) path.push(0);
    const lists: (readonly Walked[])[] = [tops];
    for (let at = 1; at < path.length; at++) {
      const above = lists[at - 1]?.[(path[at - 1] ?? 0) - 1];
      if (above === undefined)
        throw new EmbeddedInvariantError("sequencer: a snapshot's place past its tree");
      lists.push(below(above, await store.fetch(above.key)));
    }
    const pages: Uint8Array[] = [];
    let bytes = 0;
    for (;;) {
      while (path.length > 0 && (path.at(-1) ?? 0) >= (lists.at(-1)?.length ?? 0)) {
        path.pop();
        lists.pop();
      }
      if (path.length === 0 || pages.length >= LIMITS.snapshotPages) break;
      if (bytes >= LIMITS.snapshotBytes) break;
      const at = path.length - 1;
      const entry = lists[at]?.[path[at] ?? 0];
      if (entry === undefined) break;
      path[at] = (path[at] ?? 0) + 1;
      const page = await store.fetch(entry.key);
      const own = Texts.#own(page, writer, entry.aliases);
      const encoded = Bytes2.encode((out) => {
        entry.key.write(out);
        out.raw(own.encode());
      });
      pages.push(encoded);
      bytes += encoded.length;
      const children = below(entry, page);
      if (children.length > 0) {
        path.push(0);
        lists.push(children);
      }
    }
    return {
      pages,
      next: Bytes2.encode((out) => {
        for (const at of path) out.u32(at);
      }),
      done: path.length === 0,
    };
  }

  /** The pages a page names below it, read through the aliases it is read through. */
  static below(this: void, above: Walked, page: Page): Walked[] {
    return Store.children(page).map((key) => ({ key, aliases: above.aliases }));
  }

  /**
   * An order page with only `writer`'s overrides and marks, each author read through the field's
   * `aliases`; any other page as it stands.
   */
  static #own(this: void, page: Page, writer: string, aliases: Aliases): Page {
    if (page.tree !== "order" || page.body.kind !== "leaf") return page;
    const runs = page.body.runs.map((held) => {
      const extra = held.extra;
      if (extra === undefined) return held;
      const own = aliases.of(held.author).hex === writer;
      const authored = extra.authored.filter(([author]) => aliases.of(author).hex === writer);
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
    return new OrderPage(page.position, page.parent, { ...page.body, runs });
  }
}
