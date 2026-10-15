import type { Meter } from "../meter";
import type { Id, MutationCtx } from "../server";
import type { Head } from "./fields";
import { Pins } from "./pins";
import { Tops } from "./tops";

type Swept = "versions" | "orderPages" | "viewPages" | "logPages";

/**
 * What a text keeps (architecture v2 §8.1, §8.4): the newest version at or below its floor, the
 * floor being the lowest pin, open snapshot and queued record's base, and everything past it. A
 * retained version `t` reads each node's row live at `t` (`from ≤ t < until`), so deleting the rows
 * whose `until` is at or below the version the floor stands on never takes a row a retained version
 * reads. Each row is deleted once, found by one index range, a slice the meter leaves room for.
 */
export class Retention {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * Raise `doc`'s floor toward its head and collect what falls below the version it stands on, as
   * much as `meter` leaves room for; answers the floor. Only a floor that would move asks for the
   * pins, holds and queued bases below it, so the reads meet no push but one standing that far
   * behind.
   */
  async collect(doc: Head, seq: number, meter: Meter): Promise<number> {
    const db = this.ctx.db;
    const field = doc.field;
    let floor = seq;
    if (floor > doc.floor) {
      const [needed, pinned, held] = await Promise.all([
        db
          .query("queue")
          .withIndex("by_field_and_needs", (q) => q.eq("field", field).lt("needs", floor))
          .first(),
        new Pins(db).lowest(field, floor),
        db
          .query("snapshots")
          .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", floor))
          .first(),
      ]);
      floor = Math.min(floor, needed?.needs ?? floor, pinned ?? floor, held?.seq ?? floor);
    }
    floor = Math.max(doc.floor, floor);
    const kept = (await new Tops(db, field).at(floor)).seq;
    for (const [, range] of this.#swept(field, kept))
      for (;;) {
        const room = await meter.room(Number.POSITIVE_INFINITY);
        if (room === 0) return floor;
        const rows = await range(room);
        for (const row of rows) await db.delete(row._id);
        if (rows.length < room) break;
      }
    return floor;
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
