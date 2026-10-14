import type { Pages } from "../../sequence/store";
import { Tree } from "../../sequence/text/pages";
import type { Logged } from "../../sequence/text/push";
import type { Doc, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { TreePages } from "./pages";

export type Head = Doc<"heads">;
export type Row = Doc<"logPages">["rows"][number];
/** A record as the sequencer places it: a queued record's row, or a hosted write's, which none holds. */
export type Placing = Omit<Doc<"records">, "_id" | "_creationTime">;

/**
 * A sequenced field's head row and its visible tree: the head's seq, its top page held inline,
 * its copy's state and its floor. Only the sequencer writes the row, so pushes never conflict.
 */
export class Fields {
  constructor(protected readonly db: QueryCtx["db"]) {}

  async row(field: string): Promise<Head | null> {
    return await this.db
      .query("heads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  /**
   * The tree whose top is `top`, its page held inline as `head`: the field's head, or a snapshot's
   * held root, read through the component's page store.
   */
  tree(
    field: string,
    top: { id: ArrayBuffer; level: number } | undefined,
    count: number,
    head: ArrayBuffer | undefined,
  ): Tree {
    return Fields.over(
      new TreePages(this.db, field, head, top === undefined ? undefined : Bytes.of(top.id)),
      field,
      top,
      count,
    );
  }

  protected static over(
    this: void,
    pages: Pages,
    field: string,
    top: { id: ArrayBuffer; level: number } | undefined,
    count: number,
  ): Tree {
    return new Tree(
      pages,
      { field: new TextEncoder().encode(field) },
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
      head:
        row.head === undefined
          ? undefined
          : { writer: Bytes.of(row.head.writer), counter: row.head.counter },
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
      ...(logged.head === undefined
        ? {}
        : { head: { writer: Bytes.buffer(logged.head.writer), counter: logged.head.counter } }),
      ...(logged.changes === undefined ? {} : { changes: Bytes.buffer(logged.changes) }),
      ...(logged.removed === undefined ? {} : { removed: logged.removed }),
      entry: Bytes.buffer(logged.entry),
      erased: logged.erased,
      length: logged.length,
    };
  }
}
