import { EmbeddedInvariantError } from "../../lib/error";
import { decodeRoots } from "../../sequence/v2/roots";
import type { Doc, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Kinds } from "./kinds";
import { type IdFields, Lineage } from "./lineage";
import { Rendered, type Shown } from "./rendered";
import { Store } from "./store";
import { Texts } from "./texts";
import type { Install } from "../../../../../docs/spec/fields/feeds.yaml";

/** A version of a field's head a snapshot reads: a hold's fields, written or not. */
export type Version = Omit<Doc<"snapshots">, "_id" | "_creationTime">;

/** What a snapshot of a field's head answers from the version it reads ({@link Install}). */
export class Opening {
  /** The version of `doc`'s head a snapshot of it for `writer` reads, held or not. */
  static version(this: void, doc: Head, writer: string): Version {
    return {
      field: doc.field,
      writer,
      seq: doc.seq,
      ...(doc.roots === undefined ? {} : { roots: doc.roots }),
      ...(doc.tops === undefined ? {} : { tops: doc.tops }),
      count: doc.count,
    };
  }

  /**
   * One answer page of the snapshot `hold` holds from `after`, and where to go on: the pinned
   * version's pages in depth-first order, a text's trees' or any other kind's directory and the
   * trees it names, at most `snapshotPages` of them and stopping past `snapshotBytes`.
   */
  static async page(
    this: void,
    db: QueryCtx["db"],
    hold: Version,
    after: Uint8Array,
    store?: Store,
  ): Promise<{ pages: ArrayBuffer[]; next: ArrayBuffer; done: boolean }> {
    let page: { pages: Uint8Array[]; next: Uint8Array; done: boolean };
    if (hold.tops !== undefined)
      page = await Kinds.snapshot(
        db,
        hold.field,
        { seq: hold.seq, tops: Bytes.of(hold.tops) },
        hold.writer,
        after,
        store,
      );
    else {
      if (hold.roots === undefined)
        throw new EmbeddedInvariantError("sequencer: a snapshot with no tops");
      const roots = decodeRoots(Bytes.of(hold.roots));
      page = await Texts.snapshot(
        db,
        hold.field,
        hold.seq,
        Store.tops(roots).map((key) => ({ key, aliases: roots.aliases })),
        hold.writer,
        after,
        Texts.below,
        store,
      );
    }
    return {
      pages: page.pages.map((bytes) => Bytes.buffer(bytes)),
      next: Bytes.buffer(page.next),
      done: page.done,
    };
  }

  /**
   * The pairs the field's value at its head names: the snapshot an open pins is that value. A field
   * that writes a rope (every kind but a text) has one at its head's seq; its value is read only for
   * a field whose validator types `v.id`, since no other names a pair.
   */
  static async named(
    this: void,
    db: QueryCtx["db"],
    doc: Doc<"heads">,
    ids: IdFields,
    rendered: Shown | undefined,
  ) {
    const { table, rowId, name } = doc;
    if (doc.roots !== undefined || table === undefined || rowId === undefined || name === undefined)
      return [];
    if (!Lineage.typed(ids, doc)) return [];
    const shown = rendered ?? (await new Rendered(db).shown(doc));
    if (shown === undefined)
      throw new EmbeddedInvariantError(
        `sequencer: ${doc.field} at seq ${doc.seq} has no rendered value`,
      );
    return Lineage.named(ids, doc, await new Lineage(db).pairs([shown.value]));
  }

  static rooted(this: void, doc: Doc<"heads">): { root: Uint8Array; tops: Uint8Array } {
    if (doc.roots === undefined) return { root: Kinds.root(doc), tops: Kinds.head(doc).tops };
    const tops = Bytes.of(doc.roots);
    return { root: Texts.root(decodeRoots(tops), Texts.of(doc.kind) === "rich"), tops };
  }
}
