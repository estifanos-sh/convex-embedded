/**
 * The `straddle` parity stage's component calls (`bench/core/src/scale/parity.rs`), run by the
 * oracle's socket over the component's own tables: a writer's call files `records` receipts in one
 * document while its acknowledgement stands within it, a flip halves that document around its last
 * record, and the device then acknowledges every record, scheduling the retire a settle schedules
 * (docs/spec/mutations/admission.yaml, Retired). A part of the halving filed under a counter at or
 * below the acknowledgement before would lie below every range a retire reads and stay.
 */
import { v } from "convex/values";

import type { internal } from "../../src/component/_generated/api";
import { Receipts } from "../../src/component/sequenced/receipts";
import { mutation } from "../../src/component/server";
import { Reference } from "../../src/lib/reference";

const RETIRE = Reference.encode<typeof internal.steps.retire>("steps:retire");

/** The writer's call settling `records` records, one receipt document, and its admission row
 * acknowledged through `acked`. */
export const file = mutation({
  args: { writer: v.string(), records: v.number(), acked: v.number() },
  handler: async (ctx, { writer, records, acked }) => {
    const receipts = new Receipts(ctx.db, writer);
    for (let counter = 0; counter < records; counter += 1)
      await receipts.file({
        counter,
        at: ctx.db.vars.commitTs,
        claim: `${counter}`,
        seed: new ArrayBuffer(16),
        outcome: "merge",
        fields: [{ field: "straddle" }],
      });
    await receipts.close();
    await ctx.db.insert("admissions", { writer, readyThrough: records - 1, clock: 0, acked });
    return null;
  },
});

/** A flip naming the field on `counter`'s receipt (docs/spec/fields/log.yaml, Feed). */
export const flip = mutation({
  args: { writer: v.string(), counter: v.number() },
  handler: async (ctx, { writer, counter }) => {
    await new Receipts(ctx.db, writer).refuse(counter, "straddle");
    return null;
  },
});

/** How many of the counters past `acked` below `records` a resend finds its own receipt for. */
export const found = mutation({
  args: { writer: v.string(), records: v.number(), acked: v.number() },
  handler: async (ctx, { writer, records, acked }) => {
    const receipts = new Receipts(ctx.db, writer);
    let found = 0;
    for (let counter = acked + 1; counter < records; counter += 1)
      if ((await receipts.find(counter, acked))?.counter === counter) found += 1;
    return found;
  },
});

/** The device's acknowledgement moved to `acked`, as a settle records it, scheduling the retire
 * past the one before. */
export const ack = mutation({
  args: { writer: v.string(), acked: v.number() },
  handler: async (ctx, { writer, acked }) => {
    const row = await ctx.db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .unique();
    if (row === null) return null;
    const after = row.acked ?? -1;
    await ctx.db.patch("admissions", row._id, { acked });
    await ctx.scheduler.runAfter(0, RETIRE, {
      writer,
      after,
      acked,
      ready: row.readyThrough,
    });
    return null;
  },
});
