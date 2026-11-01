import type { Meter } from "../meter";
import type { MutationCtx } from "../server";
import type { Release as ReleaseLaw } from "../../../../../docs/spec/storage/component/records.md";

/**
 * The collection of a replica's record rows its pushes no longer read ({@link ReleaseLaw}):
 * those below its release point, the lowest counter its device still named pending. A device names
 * every merged or Head'ed record whose entry it has not yet held canonical, and holds one canonical
 * only once the batch that placed it committed, so a record below the point is placed; one still
 * queued (a device that named its pending wrongly) stops the sweep, which never takes a record its
 * sequencer has yet to read. The batch placing the queue row a push moved the point on runs it, as
 * far as its meter leaves room for; a later move takes the rest. It never meets a push: a push
 * reads only the records its device still names, and writes records at or past the point.
 */
export class Release {
  constructor(private readonly db: MutationCtx["db"]) {}

  /**
   * Delete as many of `hex`'s rows below `released` as `meter` leaves room for, and the Head
   * entries kept for its records there (`replaced`), each placed, so never queued.
   */
  async run(hex: string, released: number, meter: Meter): Promise<void> {
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const dead = await this.db
      .query("records")
      .withIndex("by_hex_and_counter_and_field", (q) => q.eq("hex", hex).lt("counter", released))
      .take(room);
    const queued = await Promise.all(
      dead.map((record) =>
        this.db
          .query("queue")
          .withIndex("by_record", (q) => q.eq("record", record._id))
          .first(),
      ),
    );
    const stop = queued.findIndex((entry) => entry !== null);
    const taken = stop < 0 ? dead : dead.slice(0, stop);
    await Promise.all(taken.map((record) => this.db.delete(record._id)));
    const replaced = await this.db
      .query("replaced")
      .withIndex("by_hex_and_counter", (q) => q.eq("hex", hex).lt("counter", released))
      .take(await meter.room(Number.POSITIVE_INFINITY));
    await Promise.all(replaced.map((row) => this.db.delete(row._id)));
  }
}
