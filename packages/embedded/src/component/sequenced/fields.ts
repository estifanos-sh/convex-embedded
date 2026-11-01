import type { Doc, QueryCtx } from "../server";
import type { Ranged, Twice } from "../../../../../docs/spec/storage/component/heads.md";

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

  /** {@link Twice}: the fields `names` names of a row, each by its name. */
  async each(table: string, rowId: string, names: readonly string[]): Promise<Map<string, Head>> {
    const heads = await Promise.all(names.map(async (name) => await this.at(table, rowId, name)));
    return new Map(heads.flatMap((head) => (head?.name === undefined ? [] : [[head.name, head]])));
  }

  /** {@link Ranged}: every field of a row, by its name there, in one index range. */
  async named(table: string, rowId: string): Promise<Map<string, Head>> {
    const heads = await this.db
      .query("heads")
      .withIndex("by_table_and_rowid_and_name", (q) => q.eq("table", table).eq("rowId", rowId))
      .collect();
    return new Map(heads.flatMap((head) => (head.name === undefined ? [] : [[head.name, head]])));
  }
}
