import { internal } from "../_generated/api";
import { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import type { Fresh, Head } from "./fields";
import { Floors } from "./floors";
import { Pins } from "./pins";
import { Sweeps } from "./sweeps";
import type { Stands } from "../../../../../docs/spec/fields/floor.yaml";
import type { First } from "../../../../../docs/spec/storage/component/versions.md";

/**
 * What a text keeps ({@link Stands}): the newest version at or below its floor, the
 * floor being the lowest pin, open snapshot and queued record's base, everything past it, and the
 * fold cursors standing at or past the floor. A row the version at `r` replaced is read by no
 * version past `r`, so the rows retired at or below the version the floor stands on, which their
 * retirement entries name, go without any retained version losing a row. Collection runs in
 * metered slices of its own (`Sweeps`), never in a batch, below a floor it is handed.
 */
export class Retention {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * Have `fields`' floors moved past the events of one transaction that may let them pass (pins
   * released, a hold closed, a hosted mutation's writes) by one pass of their own
   * (`sequencer.floor`): a field only hosted writes reach has no batch to move it, since a hosted
   * write reads neither pins nor queue.
   */
  static async wake(this: void, ctx: MutationCtx, fields: readonly string[]): Promise<void> {
    if (fields.length === 0) return;
    await ctx.scheduler.runAfter(0, internal.sequencer.floor, { fields: [...fields] });
  }

  /**
   * The floor pass: move `doc`'s floor to where its pins, holds and queued records let it, unless a
   * record is queued, whose batch moves it, and have it swept below it.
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
    await new Sweeps(this.ctx).owe(doc.field, floor);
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
    doc: Head | Fresh,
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
   * every version below that but version 0 ({@link First}) deleted in the transaction that moves it,
   * so a `B` read below the floor reads the floor's state and never a version whose runs the head
   * has since dropped and purged. Where `meter` leaves versions below,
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
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", 0).lt("seq", target))
      .take(room);
    for (const row of below) await db.delete(row._id);
    if (below.length < room) return target;
    const left = await db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", 0).lt("seq", target))
      .first();
    return left === null ? target : Math.max(kept, left.seq);
  }
}
