import { internal } from "../_generated/api";
import { Meter } from "../meter";
import type { Id, MutationCtx } from "../server";
import { Floors } from "./floors";
import { Tops } from "./tops";
import type { Settle } from "../../../../../docs/spec/fields/floor.yaml";
import type { First } from "../../../../../docs/spec/storage/component/versions.md";

type Swept = "versions" | "logPages" | "placements";

/**
 * Each field's one sweep ({@link Settle}): the metered slices that collect what falls below
 * its floor, one at a time, never in a batch. A floor move starts one unless one owns the field
 * (its `sweeps` row, standing from its scheduling through its last slice), which, once it has
 * collected below the floor it was handed, reads the floor again and carries on below one moved
 * since. So no two slices of a field run at once, and a floor move writes nothing a slice reads
 * but the floor its last slice reads. A batch or a push hands the floor it moved over in a job of
 * its own (`wake`), so neither reads the `sweeps` row a slice deletes.
 */
export class Sweeps {
  constructor(private readonly ctx: MutationCtx) {}

  /** Have `field` collected below `floor` by a job of its own (`sequencer.owe`). */
  static async wake(this: void, ctx: MutationCtx, field: string, floor: number): Promise<void> {
    await ctx.scheduler.runAfter(0, internal.sequencer.owe, { field, floor });
  }

  /** Have `field` collected below `floor`, which its caller just moved it to. */
  async owe(field: string, floor: number): Promise<void> {
    if ((await this.#row(field)) !== null) return;
    await this.ctx.db.insert("sweeps", { field, floor });
    await this.ctx.scheduler.runAfter(0, internal.sequencer.collect, { field });
  }

  /** One slice of `field`'s sweep; the last leaves the field, but for a floor moved since. */
  async step(field: string): Promise<void> {
    const row = await this.#row(field);
    if (row === null) return;
    const ctx = this.ctx;
    if (await this.collect(field, row.floor, new Meter(ctx))) {
      await ctx.scheduler.runAfter(0, internal.sequencer.collect, { field });
      return;
    }
    const floor = await new Floors(ctx.db).of(field);
    if (floor <= row.floor) {
      await ctx.db.delete(row._id);
      return;
    }
    await ctx.db.patch(row._id, { floor });
    await ctx.scheduler.runAfter(0, internal.sequencer.collect, { field });
  }

  async #row(field: string) {
    return await this.ctx.db
      .query("sweeps")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  /**
   * Collect what falls below the version `floor` stands on, as much as `meter` leaves room for:
   * the page rows retired at or below it, named by their retirement entries, then the versions
   * and log pages below it, then the fold cursors standing below the floor. It reads no head, pin
   * or queue, so no placement or push meets it. Answers whether any remains, for the next slice.
   */
  async collect(field: string, floor: number, meter: Meter): Promise<boolean> {
    const db = this.ctx.db;
    const kept = await new Tops(db, field).seq(floor);
    for (;;) {
      const room = await meter.room(Number.POSITIVE_INFINITY);
      if (room < 2) return true;
      const entry = await db
        .query("pageRetirements")
        .withIndex("by_field_and_retiredAt", (q) => q.eq("field", field).lte("retiredAt", kept))
        .first();
      if (entry === null) break;
      const taken = entry.pages.slice(0, room - 1);
      for (const id of taken) await db.delete(id);
      if (taken.length < entry.pages.length) {
        await db.patch(entry._id, { pages: entry.pages.slice(taken.length) });
        return true;
      }
      await db.delete(entry._id);
    }
    for (const range of this.#swept(field, kept))
      for (;;) {
        const room = await meter.room(Number.POSITIVE_INFINITY);
        if (room === 0) return true;
        const rows = await range(room);
        for (const row of rows) await db.delete(row._id);
        if (rows.length < room) break;
      }
    return await this.#spaces(field, floor, meter);
  }

  /**
   * The ranges of versions but version 0 ({@link First}), log pages and placements below `kept`, the
   * version the floor stands on.
   */
  #swept(
    field: string,
    kept: number,
  ): ((take: number) => Promise<readonly { _id: Id<Swept> }[]>)[] {
    const db = this.ctx.db;
    return [
      (take) =>
        db
          .query("versions")
          .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", 0).lt("seq", kept))
          .take(take),
      (take) =>
        db
          .query("logPages")
          .withIndex("by_field_and_last", (q) => q.eq("field", field).lte("last", kept))
          .take(take),
      (take) =>
        db
          .query("placements")
          .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", kept))
          .take(take),
    ];
  }

  /**
   * Delete the spaces replaced fold cursors left (`foldSpaces`) and the cursors standing below
   * `floor` past version 0, which no record of their writer reads again, as many rows as `meter` leaves room for:
   * a cursor is replaced first, so no cursor names a space partly deleted, then a space's pages
   * and its row last, so a slice the meter cuts finds it again. Answers whether any remains.
   */
  async #spaces(field: string, floor: number, meter: Meter): Promise<boolean> {
    const db = this.ctx.db;
    for (;;) {
      const row = await db
        .query("foldSpaces")
        .withIndex("by_field", (q) => q.eq("field", field))
        .first();
      if (row === null) {
        const cursor = await db
          .query("folds")
          .withIndex("by_field_and_base", (q) =>
            q.eq("field", field).gt("base", 0).lt("base", floor),
          )
          .first();
        if (cursor === null) return false;
        if ((await meter.room(2)) < 2) return true;
        await db.insert("foldSpaces", { field, space: cursor.space });
        await db.delete(cursor._id);
        continue;
      }
      for (const table of ["orderPages", "viewPages"] as const)
        for (;;) {
          const room = await meter.room(Number.POSITIVE_INFINITY);
          if (room === 0) return true;
          const pages = await db
            .query(table)
            .withIndex("by_field_and_space_and_position_and_from", (q) =>
              q.eq("field", field).eq("space", row.space),
            )
            .take(room);
          for (const page of pages) await db.delete(page._id);
          if (pages.length < room) break;
        }
      if ((await meter.room(1)) === 0) return true;
      await db.delete(row._id);
    }
  }
}
