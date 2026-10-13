import type { MutationCtx, QueryCtx } from "../server";

/** Where each replica record's write of a field was placed (`placements`). */
export class Placements {
  constructor(private readonly db: QueryCtx["db"]) {}

  /**
   * The seq of `hex`'s newest entry in `field` among its records below counter `below`, or 0
   * before any. Every record of the writer the sequencer places meanwhile is at or past `below`,
   * so nothing it writes lands in what this reads.
   */
  async tail(field: string, hex: string, below: number): Promise<number> {
    const placed = await this.db
      .query("placements")
      .withIndex("by_field_and_hex_and_counter", (q) =>
        Number.isFinite(below)
          ? q.eq("field", field).eq("hex", hex).lt("counter", below)
          : q.eq("field", field).eq("hex", hex),
      )
      .order("desc")
      .first();
    return placed?.seq ?? 0;
  }

  /** Record where a batch placed each replica record's write of `field`. */
  static async write(
    this: void,
    db: MutationCtx["db"],
    field: string,
    placed: readonly { readonly hex: string; readonly counter: number; readonly seq: number }[],
  ): Promise<void> {
    await Promise.all(placed.map((at) => db.insert("placements", { field, ...at })));
  }

  /**
   * Collect where record `counter` of `hex` was placed in `field` once a newer record of the field
   * below `released` was placed: no push of the writer reads past that one.
   */
  static async release(
    this: void,
    db: MutationCtx["db"],
    field: string,
    hex: string,
    counter: number,
    released: number,
  ): Promise<void> {
    const [held, newer] = await Promise.all([
      db
        .query("placements")
        .withIndex("by_field_and_hex_and_counter", (q) =>
          q.eq("field", field).eq("hex", hex).eq("counter", counter),
        )
        .unique(),
      db
        .query("placements")
        .withIndex("by_field_and_hex_and_counter", (q) =>
          q.eq("field", field).eq("hex", hex).gt("counter", counter).lt("counter", released),
        )
        .first(),
    ]);
    if (held !== null && newer !== null) await db.delete(held._id);
  }
}
