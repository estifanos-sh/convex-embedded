import { internal } from "../_generated/api";
import { Meter } from "../meter";
import type { Id, MutationCtx, QueryCtx } from "../server";
import type { Head } from "./fields";
import { Floors } from "./floors";
import { Folds } from "./folds";
import { Pins } from "./pins";
import { Tops } from "./tops";

type Swept = "versions" | "logPages" | "placements";

/**
 * What a text keeps (architecture v2 §8.1, §8.4): the newest version at or below its floor, the
 * floor being the lowest pin, open snapshot and queued record's base, everything past it, and the
 * fold cursors standing at or past the floor. A row the version at `r` replaced is read by no
 * version past `r`, so the rows retired at or below the version the floor stands on, which their
 * retirement entries name, go without any retained version losing a row. Collection runs in
 * metered slices of its own (`sequencer.collect`), never in a batch, below a floor it is handed.
 */
export class Retention {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * Have `field`'s floor moved past an event that may let it pass (a pin released, a hold closed,
   * a hosted write) by a pass of its own (`sequencer.floor`): a field only hosted writes reach has
   * no batch to move it, since a hosted write reads neither pins nor queue.
   */
  static async wake(this: void, ctx: MutationCtx, field: string): Promise<void> {
    await ctx.scheduler.runAfter(0, internal.sequencer.floor, { field });
  }

  /** Collect below `floor`, which a batch or the floor pass just moved, in slices of its own. */
  static async sweep(this: void, ctx: MutationCtx, field: string, floor: number): Promise<void> {
    await ctx.scheduler.runAfter(0, internal.sequencer.collect, { field, floor });
  }

  /**
   * The floor pass: move `doc`'s floor to where its pins, holds and queued records let it, unless a
   * record is queued, whose batch moves it, and sweep below it.
   */
  async pass(doc: Head): Promise<void> {
    const db = this.ctx.db;
    const queued = await db
      .query("queue")
      .withIndex("by_field", (q) => q.eq("field", doc.field))
      .first();
    if (queued !== null) return;
    const kept = await new Floors(db).of(doc.field);
    const floor = await Retention.settle(
      db,
      doc.field,
      await Retention.floor(db, doc, kept, doc.seq),
      kept,
      new Meter(this.ctx),
    );
    if (floor <= kept) return;
    await Floors.move(db, doc.field, floor);
    await Retention.sweep(this.ctx, doc.field, floor);
  }

  /**
   * The oldest seq `doc` keeps but for pins (the feed's `kept`): its head, its queued records'
   * needs and its open holds, never below its floor. A device whose pin stands below it raises the
   * pin to it, so the floor passes a base no record of it still needs.
   */
  static async kept(this: void, db: QueryCtx["db"], doc: Head, floor: number): Promise<number> {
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
    return Math.max(floor, Math.min(doc.seq, needed?.needs ?? doc.seq, held?.seq ?? doc.seq));
  }

  /**
   * `doc`'s floor once its head reaches `seq`: the lowest pin, open snapshot and queued record's
   * base, never below `kept`, the floor it had. Only a floor that would move asks, and only below
   * where it would move to. The queue is read below where the pins and holds let the floor go: a
   * pinned replica's records need no seq below its pin, so a push of one meets no floor read.
   */
  static async floor(
    this: void,
    db: QueryCtx["db"],
    doc: Head,
    kept: number,
    seq: number,
  ): Promise<number> {
    const field = doc.field;
    if (seq <= kept) return kept;
    const [pinned, held] = await Promise.all([
      new Pins(db).lowest(field, seq),
      db
        .query("snapshots")
        .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", seq))
        .first(),
    ]);
    const bound = Math.min(seq, pinned ?? seq, held?.seq ?? seq);
    if (bound <= kept) return kept;
    const needed = await db
      .query("queue")
      .withIndex("by_field_and_needs", (q) => q.eq("field", field).lt("needs", bound))
      .first();
    return Math.max(kept, Math.min(bound, needed?.needs ?? bound));
  }

  /**
   * Stand a field's floor, moving from `kept` to `floor`, on a version: the newest at or below it,
   * every version below that deleted in the transaction that moves it, so a `B` read below the
   * floor, which reads the oldest version held, reads the floor's state (§8.3) and never a
   * version whose runs the head has since dropped and purged. Where `meter` leaves versions below,
   * the floor stands on the oldest of them.
   */
  static async settle(
    this: void,
    db: MutationCtx["db"],
    field: string,
    floor: number,
    kept: number,
    meter: Meter,
  ): Promise<number> {
    if (floor <= kept) return kept;
    const newest = await db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).lte("seq", floor))
      .order("desc")
      .first();
    const target = newest?.seq ?? kept;
    if (target <= kept) return kept;
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const below = await db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", target))
      .take(room);
    for (const row of below) await db.delete(row._id);
    if (below.length < room) return target;
    const left = await db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", target))
      .first();
    return left === null ? target : Math.max(kept, left.seq);
  }

  /**
   * Collect what falls below the version `floor` stands on, as much as `meter` leaves room for:
   * the page rows retired at or below it, named by their retirement entries, then the versions
   * and log pages below it, then the fold cursors standing below the floor. Answers whether any
   * remains, for the next slice.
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
    return Folds.collect(db, field, floor, meter);
  }

  /** The ranges of versions, log pages and placements below `kept`, the version the floor stands on. */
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
      (take) =>
        db
          .query("placements")
          .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", kept))
          .take(take),
    ];
  }
}
