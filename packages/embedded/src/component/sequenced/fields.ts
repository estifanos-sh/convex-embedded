import { EmbeddedInvariantError } from "../../lib/error";
import { Page, Tree } from "../../sequence/proto/pages";
import type { Logged } from "../../sequence/proto/push";
import type { Doc, Id, QueryCtx } from "../server";
import { Bytes } from "./bytes";

export type Head = Doc<"heads">;
export type Row = Doc<"logPages">["rows"][number];

/**
 * A sequenced field's head row and its visible tree: the head's seq, its top page held inline,
 * its copy's state and its floor. Only the sequencer writes the row, so pushes never conflict.
 */
export class Fields {
  /** The document of each stored page this call loaded, by its hex id. */
  protected readonly loaded = new Map<string, Id<"treePages">>();

  constructor(protected readonly db: QueryCtx["db"]) {}

  async row(field: string): Promise<Head | null> {
    return await this.db
      .query("heads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  /**
   * The tree whose top is `top`, its page held inline as `head`: the field's head, or a snapshot's
   * held root.
   */
  tree(
    field: string,
    top: { id: ArrayBuffer; level: number } | undefined,
    count: number,
    head: ArrayBuffer | undefined,
  ): Tree {
    const inline = head === undefined ? undefined : Page.decode(Bytes.of(head));
    return new Tree(
      async (id) => {
        if (inline !== undefined && Bytes.equal(id, inline.id)) return inline;
        const page = await this.db
          .query("treePages")
          .withIndex("by_field_and_id", (q) => q.eq("field", field).eq("id", Bytes.buffer(id)))
          .first();
        if (page === null) throw new EmbeddedInvariantError("sequencer: a page the tree names");
        const decoded = Page.decode(Bytes.of(page.data));
        this.loaded.set(decoded.key, page._id);
        return decoded;
      },
      top === undefined ? undefined : { id: Bytes.of(top.id), level: top.level },
      count,
    );
  }

  static logged(this: void, row: Row): Logged {
    return {
      seq: row.seq,
      base: row.base,
      writer: Bytes.of(row.writer),
      counter: row.counter,
      changes: row.changes === undefined ? undefined : Bytes.of(row.changes),
      removed: row.removed,
      entry: Bytes.of(row.entry),
      erased: row.erased,
      length: row.length,
    };
  }

  static row(this: void, logged: Logged): Row {
    return {
      seq: logged.seq,
      base: logged.base,
      writer: Bytes.buffer(logged.writer),
      counter: logged.counter,
      ...(logged.changes === undefined ? {} : { changes: Bytes.buffer(logged.changes) }),
      ...(logged.removed === undefined ? {} : { removed: logged.removed }),
      entry: Bytes.buffer(logged.entry),
      erased: logged.erased,
      length: logged.length,
    };
  }
}
