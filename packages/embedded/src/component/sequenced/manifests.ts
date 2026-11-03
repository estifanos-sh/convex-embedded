import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Fresh, Head } from "./fields";
import type { Manifest } from "../../../../../docs/spec/storage/component/heads.md";

/** {@link Manifest}: what a read that does not show a field answers of it. */
export class Manifests {
  constructor(private readonly db: QueryCtx["db"]) {}

  async named(table: string, rowId: string): Promise<Map<string, Doc<"manifests">>> {
    const rows = await this.db
      .query("manifests")
      .withIndex("by_table_and_rowid_and_name", (q) => q.eq("table", table).eq("rowId", rowId))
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
}
