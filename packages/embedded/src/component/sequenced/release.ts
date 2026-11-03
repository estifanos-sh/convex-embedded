import { internal } from "../_generated/api";
import type { Meter } from "../meter";
import type { MutationCtx } from "../server";
import type { Release as ReleaseLaw } from "../../../../../docs/spec/storage/component/records.md";

/**
 * The counters a push moved its replica's release point across: from the point before, below
 * `to`; at `from`, past `field` once a slice read that far.
 */
export interface Released {
  readonly from: number;
  readonly to: number;
  readonly field?: string;
}

/** The collection of a replica's record rows its pushes no longer read ({@link ReleaseLaw}). */
export class Release {
  constructor(private readonly db: MutationCtx["db"]) {}

  /** Have `hex`'s rows of `released` collected by a job of its own (`sequencer.release`). */
  static async hand(this: void, ctx: MutationCtx, hex: string, released: Released): Promise<void> {
    await ctx.scheduler.runAfter(0, internal.sequencer.release, { hex, ...released });
  }

  /**
   * Delete what `meter` leaves room for of `hex`'s rows of `released`; where the rest starts, past
   * every row read.
   */
  async run(hex: string, released: Released, meter: Meter): Promise<Released | undefined> {
    const { from, to } = released;
    if (await meter.spent()) return released;
    for await (const row of this.db
      .query("replaced")
      .withIndex("by_hex_and_counter", (q) =>
        q.eq("hex", hex).gte("counter", from).lt("counter", to),
      )) {
      await this.db.delete(row._id);
      if (await meter.spent()) return released;
    }
    for (const range of this.#records(hex, released)) {
      for await (const record of range) {
        const queued = await this.db
          .query("queue")
          .withIndex("by_record", (q) => q.eq("record", record._id))
          .first();
        if (queued === null) await this.db.delete(record._id);
        if (await meter.spent()) return { from: record.counter, to, field: record.field };
      }
    }
    return undefined;
  }

  #records(hex: string, { from, to, field }: Released) {
    const index = "by_hex_and_counter_and_field";
    const records = () => this.db.query("records");
    if (field === undefined)
      return [
        records().withIndex(index, (q) => q.eq("hex", hex).gte("counter", from).lt("counter", to)),
      ];
    return [
      records().withIndex(index, (q) => q.eq("hex", hex).eq("counter", from).gt("field", field)),
      records().withIndex(index, (q) => q.eq("hex", hex).gt("counter", from).lt("counter", to)),
    ];
  }
}
