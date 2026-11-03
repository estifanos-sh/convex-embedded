import type { Usage } from "../../lib/limit";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Fresh, Head } from "./fields";
import { Store } from "./store";
import type { Manifest, Ranged } from "../../../../../docs/spec/storage/component/heads.md";

/** {@link Manifest}: what a read that does not show a field answers of it. */
export class Manifests {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Ranged}: a row's manifests from the name `from` to `to`, in one index range. */
  async named(
    table: string,
    rowId: string,
    from: string,
    to: string,
  ): Promise<Map<string, Doc<"manifests">>> {
    const rows = await this.db
      .query("manifests")
      .withIndex("by_table_and_rowid_and_name", (q) =>
        q.eq("table", table).eq("rowId", rowId).gte("name", from).lte("name", to),
      )
      .collect();
    return new Map(rows.map((row) => [row.name, row]));
  }

  static async insert(
    this: void,
    db: MutationCtx["db"],
    head: Head | Fresh,
    seq: number,
  ): Promise<void> {
    const { field, table, rowId, name, lineage } = head;
    if (table === undefined || rowId === undefined || name === undefined) return;
    await db.insert("manifests", {
      table,
      rowId,
      name,
      field,
      ...(lineage === undefined ? {} : { lineage }),
      started: seq > 0,
    });
  }

  static async start(this: void, db: MutationCtx["db"], field: string): Promise<void> {
    const row = await db
      .query("manifests")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    if (row !== null && !row.started) await db.patch("manifests", row._id, { started: true });
  }

  /** A start's or a first move's read and write of a field's manifest: a patch reads it again. */
  static cost(
    this: void,
    table: string,
    rowId: string,
    name: string,
    field: string,
    lineage: string | undefined,
  ): Partial<Usage> {
    const bytes = Store.size({
      table,
      rowId,
      name,
      field,
      ...(lineage === undefined ? {} : { lineage }),
      started: false,
    });
    return {
      databaseQueries: 1,
      documentsRead: 2,
      bytesRead: 2 * bytes,
      documentsWritten: 1,
      bytesWritten: bytes,
    };
  }
}
