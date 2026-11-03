import { internal } from "../_generated/api";
import { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import type { Pin, PinAnswer } from "./answers";
import { Capabilities } from "./capabilities";
import { Detached } from "./detached";
import type { Handles } from "./handles";
import type { Fresh, Head } from "./fields";
import { Floors } from "./floors";
import { Pins } from "./pins";
import { Retired } from "./retired";
import { Sweeps } from "./sweeps";
import type { Stands } from "../../../../../docs/spec/fields/floor.yaml";
import type { Instead } from "../../../../../docs/spec/fields/detached.yaml";
import type { Retired as RetiredLaw } from "../../../../../docs/spec/fields/pins.yaml";
import type { First } from "../../../../../docs/spec/storage/component/versions.md";

/** The most one pin spends: a release waking its field's pass, which reads its pins and queue. */
const PIN = { databaseQueries: 7, documentsRead: 7, documentsWritten: 3, functionsScheduled: 1 };

/**
 * What a text keeps ({@link Stands}): the newest version at or below its floor, the
 * floor being the lowest pin, open snapshot and queued record's base, everything past it, and the
 * fold cursors standing at or past the floor. A row the version at `r` replaced is read by no
 * version past `r`, so the rows retired at or below the version the floor stands on, which their
 * retirement entries name, go without any retained version losing a row. Collection runs in
 * metered slices of its own (`Sweeps`), never in a batch, below a floor it is handed.
 */
export class Retention {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly sweeps: Sweeps,
  ) {}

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
   * record is queued, whose batch moves it, and have it swept below it, settling as `meter` allows;
   * a detached field's floor stays ({@link Instead}).
   */
  async pass(doc: Head, meter: Meter): Promise<void> {
    const db = this.ctx.db;
    const queued = await db
      .query("queue")
      .withIndex("by_field", (q) => q.eq("field", doc.field))
      .first();
    if (queued !== null) return;
    const row = await new Floors(db).row(doc.field);
    const kept = row?.floor ?? 0;
    const floor = await Retention.settle(
      db,
      doc.field,
      await Retention.floor(db, doc, kept, doc.seq),
      kept,
      meter,
    );
    if (floor <= kept || (await Detached.marked(db, doc.field))) return;
    await Floors.move(db, doc.field, floor, row);
    await this.sweeps.owe(doc.field, floor);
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
    return await new Floors(db).past(
      field,
      Math.min(doc.seq, needed?.needs ?? doc.seq, held?.seq ?? doc.seq),
    );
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

  /**
   * Apply `writer`'s carried pins in order, as many as the transaction holds room for past a
   * step's reserve, their rows and floors read together; answers each one it took up, in order,
   * and the device carries the rest again, so no call reads past what it holds. A pin raises the
   * writer's own, releases it, or, for a field the writer holds no pin of, starts one once its
   * capability is this deployment's for `identity`: a replica pins only a field a page disclosed
   * to it. A first pin the capability does not prove pins nothing and is answered with its
   * refusal. A retired writer takes none ({@link RetiredLaw}).
   */
  static async apply(
    this: void,
    ctx: MutationCtx,
    secret: Uint8Array | undefined,
    writer: string,
    identity: string | undefined,
    pins: readonly Pin[],
    handles: Handles | undefined,
  ): Promise<PinAnswer[]> {
    const db = ctx.db;
    if (await new Retired(db).has(writer)) return [];
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const floors = new Floors(db);
    const detached = new Detached(ctx, handles);
    const taking = await Pins.room(ctx, pins, PIN);
    const rows = await Pins.rows(db, writer, taking);
    const released: string[] = [];
    const answers = await Promise.all(
      taking.map(async ({ field, seq, capability }, at): Promise<PinAnswer> => {
        const held = rows[at] ?? null;
        if (seq === undefined) {
          if (held !== null) {
            await db.delete(held._id);
            if (!(await detached.wake(field))) released.push(field);
          }
          return null;
        }
        if (held === null) {
          const refusal = await Pins.refusal(capabilities, floors, identity, field, capability);
          if (refusal !== undefined) return { code: "EMBEDDED_INVALID_ARGUMENT", refusal };
        }
        // A raise wakes no floor pass: the field's next placement, a batch's or a hosted write's,
        // moves its floor past it, so a pin raised on every push schedules nothing.
        if (held === null) await db.insert("pins", { field, writer, seq });
        else if (seq > held.seq) await db.patch(held._id, { seq });
        return null;
      }),
    );
    await Retention.wake(ctx, released);
    return answers;
  }

  /**
   * Release as many of `writer`'s pins as `meter` leaves room for, waking each field whose
   * collection waits on them (`Detached`); whether more remain.
   */
  static async release(
    this: void,
    ctx: MutationCtx,
    writer: string,
    meter: Meter,
    handles: Handles | undefined,
  ): Promise<boolean> {
    const room = await meter.parts(PIN);
    const held = await ctx.db
      .query("pins")
      .withIndex("by_writer_and_field", (q) => q.eq("writer", writer))
      .take(room);
    const detached = new Detached(ctx, handles);
    const attached = await Promise.all(
      held.map(async (pin) => {
        await ctx.db.delete(pin._id);
        return (await detached.wake(pin.field)) ? [] : [pin.field];
      }),
    );
    await Retention.wake(ctx, attached.flat());
    return room > 0 && held.length === room;
  }
}
