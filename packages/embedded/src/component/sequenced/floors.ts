import type { MutationCtx, QueryCtx } from "../server";

/**
 * Each field's floor (`floors`), apart from its head: only a batch's floor step and the floor pass
 * (`sequencer.floor`) move it, so a hosted write or a push never meets either, and a field no
 * floor has moved stands at 0.
 */
export class Floors {
  constructor(private readonly db: QueryCtx["db"]) {}

  async of(field: string): Promise<number> {
    return (await this.#row(field))?.floor ?? 0;
  }

  /** Raise `field`'s floor to `floor`; a floor never moves down. */
  static async move(
    this: void,
    db: MutationCtx["db"],
    field: string,
    floor: number,
  ): Promise<void> {
    const row = await new Floors(db).#row(field);
    if (row === null) await db.insert("floors", { field, floor });
    else if (floor > row.floor) await db.patch(row._id, { floor });
  }

  async #row(field: string) {
    return await this.db
      .query("floors")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }
}
