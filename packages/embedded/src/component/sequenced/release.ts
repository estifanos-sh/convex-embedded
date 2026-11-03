import { internal } from "../_generated/api";
import type { Meter } from "../meter";
import type { Doc, MutationCtx } from "../server";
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
    const room = await meter.room(Number.POSITIVE_INFINITY);
    if (room === 0) return released;
    const replaced = await this.db
      .query("replaced")
      .withIndex("by_hex_and_counter", (q) =>
        q.eq("hex", hex).gte("counter", from).lt("counter", to),
      )
      .take(room);
    await Promise.all(replaced.map((row) => this.db.delete(row._id)));
    const below = replaced.length < room ? to : (replaced.at(-1)?.counter ?? to);
    const left = await meter.room(Number.POSITIVE_INFINITY);
    const records = left === 0 ? [] : await this.#records(hex, released, below, left);
    const queued = await Promise.all(
      records.map((record) =>
        this.db
          .query("queue")
          .withIndex("by_record", (q) => q.eq("record", record._id))
          .first(),
      ),
    );
    await Promise.all(
      records.flatMap((record, at) => (queued[at] === null ? [this.db.delete(record._id)] : [])),
    );
    const last = records.at(-1);
    if (last !== undefined && records.length === left)
      return { from: last.counter, to, field: last.field };
    if (left === 0 || below === from) return released;
    return below < to ? { from: below, to } : undefined;
  }

  async #records(
    hex: string,
    { from, field }: Released,
    below: number,
    limit: number,
  ): Promise<Doc<"records">[]> {
    const index = "by_hex_and_counter_and_field";
    if (field === undefined)
      return await this.db
        .query("records")
        .withIndex(index, (q) => q.eq("hex", hex).gte("counter", from).lt("counter", below))
        .take(limit);
    if (below === from) return [];
    const rest = await this.db
      .query("records")
      .withIndex(index, (q) => q.eq("hex", hex).eq("counter", from).gt("field", field))
      .take(limit);
    if (rest.length === limit) return rest;
    const after = await this.db
      .query("records")
      .withIndex(index, (q) => q.eq("hex", hex).gt("counter", from).lt("counter", below))
      .take(limit - rest.length);
    return [...rest, ...after];
  }
}
