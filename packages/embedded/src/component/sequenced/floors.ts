import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Quiet } from "../../../../../docs/spec/fields/feeds.yaml";

/**
 * Each field's floor (`floors`), apart from its head: only a batch's floor step and the floor pass
 * (`sequencer.floor`) move it, so a hosted write or a push never meets either, and a field no
 * floor has moved stands at 0.
 */
export class Floors {
  constructor(private readonly db: QueryCtx["db"]) {}

  async of(field: string): Promise<number> {
    return (await this.row(field))?.floor ?? 0;
  }

  /** Raise `field`'s floor, `row` as its caller read it, to `floor`; a floor never moves down. */
  static async move(
    this: void,
    db: MutationCtx["db"],
    field: string,
    floor: number,
    row?: Doc<"floors"> | null,
  ): Promise<void> {
    const held = row === undefined ? await new Floors(db).row(field) : row;
    if (held === null) await db.insert("floors", { field, floor });
    else if (floor > held.floor) await db.patch(held._id, { floor });
  }

  async row(field: string): Promise<Doc<"floors"> | null> {
    return await this.db
      .query("floors")
      .withIndex("by_field_and_floor", (q) => q.eq("field", field))
      .unique();
  }

  /** Whether `field`'s floor stands above `seq`, read as that range alone ({@link Quiet}). */
  async above(field: string, seq: number): Promise<boolean> {
    return (await this.past(field, seq)) > seq;
  }

  /** `field`'s floor where it stands above `seq`, else `seq`, read as that range alone ({@link Quiet}). */
  async past(field: string, seq: number): Promise<number> {
    const row = await this.db
      .query("floors")
      .withIndex("by_field_and_floor", (q) => q.eq("field", field).gt("floor", seq))
      .first();
    return row?.floor ?? seq;
  }
}
