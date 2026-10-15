import type { Meter } from "../meter";
import type { Id, MutationCtx } from "../server";
import type { Head } from "./fields";
import { Folds } from "./folds";
import { Pins } from "./pins";
import { Tops } from "./tops";

type Swept = "versions" | "orderPages" | "viewPages" | "logPages";

/**
 * What a text keeps (architecture v2 §8.1, §8.4): the newest version at or below its floor, the
 * floor being the lowest pin, open snapshot and queued record's base, everything past it, and the
 * fold cursors standing at or past the floor. A
 * retained version `t` reads each node's row live at `t` (`from ≤ t < until`), so deleting the rows
 * whose `until` is at or below the version the floor stands on never takes a row a retained version
 * reads. Each row is deleted once, found by one index range, a slice the meter leaves room for.
 */
export class Retention {
  constructor(private readonly ctx: MutationCtx) {}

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
   * Collect what falls below the version `floor` stands on, as much as `meter` leaves room for.
   */
  async collect(field: string, floor: number, meter: Meter): Promise<void> {
    const db = this.ctx.db;
    const kept = (await new Tops(db, field).at(floor)).seq;
    for (const [, range] of this.#swept(field, kept))
      for (;;) {
        const room = await meter.room(Number.POSITIVE_INFINITY);
        if (room === 0) return;
        const rows = await range(room);
        for (const row of rows) await db.delete(row._id);
        if (rows.length < room) break;
      }
    await Folds.collect(db, field, floor, meter);
  }

  /** The ranges of rows below `kept`, the version the floor stands on, by table. */
  #swept(
    field: string,
    kept: number,
  ): [Swept, (take: number) => Promise<readonly { _id: Id<Swept> }[]>][] {
    const db = this.ctx.db;
    return [
      [
        "versions",
        (take) =>
          db
            .query("versions")
            .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", kept))
            .take(take),
      ],
      [
        "orderPages",
        (take) =>
          db
            .query("orderPages")
            .withIndex("by_field_and_until", (q) =>
              q.eq("field", field).gte("until", 0).lte("until", kept),
            )
            .take(take),
      ],
      [
        "viewPages",
        (take) =>
          db
            .query("viewPages")
            .withIndex("by_field_and_until", (q) =>
              q.eq("field", field).gte("until", 0).lte("until", kept),
            )
            .take(take),
      ],
      [
        "logPages",
        (take) =>
          db
            .query("logPages")
            .withIndex("by_field_and_last", (q) => q.eq("field", field).lte("last", kept))
            .take(take),
      ],
    ];
  }
}
