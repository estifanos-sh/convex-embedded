import { internal } from "../_generated/api";
import type { Meter } from "../meter";
import type { MutationCtx } from "../server";
import type { Release as ReleaseLaw } from "../../../../../docs/spec/storage/component/records.md";

/** The counters a push moved its replica's release point across: from the point before, below `to`. */
export interface Released {
  readonly from: number;
  readonly to: number;
}

/** The collection of a replica's record rows its pushes no longer read ({@link ReleaseLaw}). */
export class Release {
  constructor(private readonly db: MutationCtx["db"]) {}

  /** Have `hex`'s rows of `released` collected by a job of its own (`sequencer.release`). */
  static async hand(this: void, ctx: MutationCtx, hex: string, released: Released): Promise<void> {
    await ctx.scheduler.runAfter(0, internal.sequencer.release, { hex, ...released });
  }

  /** Delete what `meter` leaves room for of `hex`'s rows of `released`; where the rest starts. */
  async run(hex: string, { from, to }: Released, meter: Meter): Promise<number | undefined> {
    const room = await meter.room(Number.POSITIVE_INFINITY);
    if (room === 0) return from;
    const dead = await this.db
      .query("records")
      .withIndex("by_hex_and_counter_and_field", (q) =>
        q.eq("hex", hex).gte("counter", from).lt("counter", to),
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
    await Promise.all(
      dead.flatMap((record, at) => (queued[at] === null ? [this.db.delete(record._id)] : [])),
    );
    let reach = dead.length < room ? to : (dead.at(-1)?.counter ?? to);
    const left = await meter.room(Number.POSITIVE_INFINITY);
    const replaced =
      left === 0
        ? []
        : await this.db
            .query("replaced")
            .withIndex("by_hex_and_counter", (q) =>
              q.eq("hex", hex).gte("counter", from).lt("counter", reach),
            )
            .take(left);
    await Promise.all(replaced.map((row) => this.db.delete(row._id)));
    if (replaced.length === left) reach = Math.min(reach, replaced.at(-1)?.counter ?? from);
    return reach < to ? reach : undefined;
  }
}
