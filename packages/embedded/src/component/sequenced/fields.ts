import type { Doc, QueryCtx } from "../server";

export type Head = Doc<"heads">;
export type Row = Doc<"logPages">["rows"][number];
/** A record as the sequencer places it: a queued record's row, or a hosted write's, which none holds. */
export type Placing = Omit<Doc<"records">, "_id" | "_creationTime">;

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
}
