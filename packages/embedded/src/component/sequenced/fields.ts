import type { Doc, QueryCtx } from "../server";

export type Head = Doc<"heads">;
export type Row = Doc<"logPages">["rows"][number];
/** A record as the sequencer places it: a queued record's row, or a hosted write's, which none holds. */
export type Placing = Omit<Doc<"records">, "_id" | "_creationTime">;
/** A head no row holds yet: a field a restore's first write starts where it places. */
export type Fresh = Omit<Head, "_id" | "_creationTime"> & { readonly _id?: undefined };

/**
 * A sequenced field's head row: its seq, a text's version tops or any other kind's state, and its
 * floor. Only the sequencer and a hosted write write it, so pushes never conflict.
 */
export class Fields {
  constructor(protected readonly db: QueryCtx["db"]) {}

  async row(field: string): Promise<Head | null> {
    return await this.db
      .query("heads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  async at(table: string, rowId: string, name: string): Promise<Head | null> {
    return await this.db
      .query("heads")
      .withIndex("by_table_and_rowid_and_name", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("name", name),
      )
      .unique();
  }

  /** Whether the row holds a field named `name`: whether a write has started it. */
  async has(table: string, rowId: string, name: string): Promise<boolean> {
    const head = await this.db
      .query("heads")
      .withIndex("by_table_and_rowid_and_name", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("name", name),
      )
      .first();
    return head !== null;
  }

  /** Every field of a row, by its name there: one index range, whatever the row's fields. */
  async named(table: string, rowId: string): Promise<Map<string, Head>> {
    const heads = await this.db
      .query("heads")
      .withIndex("by_table_and_rowid_and_name", (q) => q.eq("table", table).eq("rowId", rowId))
      .collect();
    return new Map(heads.flatMap((head) => (head.name === undefined ? [] : [[head.name, head]])));
  }
}
