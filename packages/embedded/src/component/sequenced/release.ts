import type { Meter } from "../meter";
import type { MutationCtx } from "../server";

/**
 * The collection of a replica's merged record rows its pushes no longer read (protocol §4.2):
 * those below its release point, the lowest counter its device still named pending. A device names
 * every merged record it has not yet held canonical, and holds one canonical only once the batch
 * that placed it committed, so a record below the point is placed; one still queued (a device that
 * named its pending wrongly) stops the sweep, which never takes a record its sequencer has yet to
 * read. It runs as a job of its own, so a push writes nothing for it but its release point, and
 * its range holds merged records alone, so it never meets the batch deleting a Head record, nor a
 * push, which reads only the records its device still names.
 */
export class Release {
  constructor(private readonly db: MutationCtx["db"]) {}

  /** Delete as many of `hex`'s rows below `released` as `meter` leaves room for; whether more remain. */
  async run(hex: string, released: number, meter: Meter): Promise<boolean> {
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const dead = await this.db
      .query("records")
      .withIndex("by_hex_and_merged_and_counter", (q) =>
        q.eq("hex", hex).eq("merged", true).lt("counter", released),
      )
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
    return stop < 0 && room > 0 && dead.length === room;
  }
}
