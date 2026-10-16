import { internal } from "../_generated/api";
import type { Meter } from "../meter";
import type { Id, MutationCtx, QueryCtx } from "../server";
import type { Head } from "./fields";
import { Folds } from "./folds";
import { Pins } from "./pins";
import { Tops } from "./tops";

type Swept = "versions" | "logPages";

/**
 * What a text keeps (architecture v2 §8.1, §8.4): the newest version at or below its floor, the
 * floor being the lowest pin, open snapshot and queued record's base, everything past it, and the
 * fold cursors standing at or past the floor. A row the version at `r` replaced is read by no
 * version past `r`, so the rows retired at or below the version the floor stands on, which their
 * retirement entries name, go without any retained version losing a row. Collection runs in
 * metered slices of its own (`sequencer.collect`), never in a batch.
 */
export class Retention {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * Have `field`'s floor moved and collected below in a slice of its own (`sequencer.collect`):
   * an event that may let it pass (a pin released or raised, a hold closed), on a field only
   * hosted writes may reach, which read neither pins nor queue.
   */
  static async wake(this: void, ctx: MutationCtx, field: string): Promise<void> {
    await ctx.scheduler.runAfter(0, internal.sequencer.collect, { field });
  }

  /**
   * The oldest seq `doc` keeps but for pins (the feed's `kept`): its head, its queued records'
   * needs and its open holds, never below its floor. A device whose pin stands below it raises the
   * pin to it, so the floor passes a base no record of it still needs.
   */
  static async kept(this: void, db: QueryCtx["db"], doc: Head): Promise<number> {
    const field = doc.field;
    const [needed, held] = await Promise.all([
      db
        .query("queue")
        .withIndex("by_field_and_needs", (q) => q.eq("field", field))
        .first(),
      db
        .query("snapshots")
        .withIndex("by_field_and_seq", (q) => q.eq("field", field))
        .first(),
    ]);
    return Math.max(doc.floor, Math.min(doc.seq, needed?.needs ?? doc.seq, held?.seq ?? doc.seq));
  }

  /**
   * `doc`'s floor once its head reaches `seq`: the lowest pin, open snapshot and queued record's
   * base, never below the floor it had. Only a floor that would move asks, and only below where it
   * would move to, so the reads meet no push but one standing that far behind.
   */
  async floor(doc: Head, seq: number): Promise<number> {
    const db = this.ctx.db;
    const field = doc.field;
    if (seq <= doc.floor) return doc.floor;
    const [needed, pinned, held] = await Promise.all([
      db
        .query("queue")
        .withIndex("by_field_and_needs", (q) => q.eq("field", field).lt("needs", seq))
        .first(),
      new Pins(db).lowest(field, seq),
      db
        .query("snapshots")
        .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", seq))
        .first(),
    ]);
    return Math.max(
      doc.floor,
      Math.min(seq, needed?.needs ?? seq, pinned ?? seq, held?.seq ?? seq),
    );
  }

  /**
   * Collect what falls below the version `floor` stands on, as much as `meter` leaves room for:
   * the page rows retired at or below it, named by their retirement entries, then the versions
   * and log pages below it, then the fold cursors standing below the floor. Answers whether any
   * remains, for the next slice.
   */
  async collect(field: string, floor: number, meter: Meter): Promise<boolean> {
    const db = this.ctx.db;
    const kept = (await new Tops(db, field).at(floor)).seq;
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
    await Folds.collect(db, field, floor, meter);
    return false;
  }

  /** The ranges of versions and log pages below `kept`, the version the floor stands on. */
  #swept(
    field: string,
    kept: number,
  ): ((take: number) => Promise<readonly { _id: Id<Swept> }[]>)[] {
    const db = this.ctx.db;
    return [
      (take) =>
        db
          .query("versions")
          .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", kept))
          .take(take),
      (take) =>
        db
          .query("logPages")
          .withIndex("by_field_and_last", (q) => q.eq("field", field).lte("last", kept))
          .take(take),
    ];
  }
}
