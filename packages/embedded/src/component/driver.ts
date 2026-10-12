import { v } from "convex/values";

import { LIMITS } from "../lib/limits";
import { internal } from "./_generated/api";
import type { Id } from "./_generated/dataModel";
import { internalAction, internalMutation, internalQuery } from "./server";
import { Batch } from "./sequenced/batch";
import { Driver } from "./sequenced/driver";

// The sequencer's driver (protocol §4.2, `Driver`): one action places every field's queue in
// batches, started by a push's wake and stopped, resumed and relayed under a term.

/**
 * A push's wake: start the sequencer driver unless it runs. A wake that finds it running writes
 * nothing, so it conflicts with nothing; the driver reads every queue before it stops, so a record
 * queued while it ran is placed by it.
 */
export const wake = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null) return null;
    if (driver.running) {
      // A driver whose job is gone (it failed, or was canceled) runs nothing: start another.
      const job = driver.job === undefined ? null : await ctx.db.system.get(driver.job);
      if (job === null || job.state.kind === "pending" || job.state.kind === "inProgress")
        return null;
    }
    const term = driver.term + 1;
    const job = await ctx.scheduler.runAfter(0, internal.driver.drive, { term });
    await ctx.db.patch(driver._id, { running: true, job, term });
    return null;
  },
});

export const drive = internalAction({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    await new Driver(ctx, term).run();
    return null;
  },
});

/** Hand the driver's term to a fresh `drive`, recording its job so a wake can tell it lives. */
export const relay = internalMutation({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term) return null;
    const job = await ctx.scheduler.runAfter(0, internal.driver.drive, { term });
    await ctx.db.patch(driver._id, { job });
    return null;
  },
});

/**
 * Every field's oldest `limit` queued records, in arrival order, but those of the batches `after`
 * (placed, or being placed as this reads): the next batch of each. A listing reads at most
 * `sequencerListing` queue documents, so a long backlog never fills a query.
 */
export const queued = internalQuery({
  args: { limit: v.number(), after: v.array(v.id("queue")) },
  returns: v.array(v.object({ field: v.string(), ids: v.array(v.id("queue")) })),
  handler: async (ctx, { limit, after }) => {
    const placing = new Set<string>(after);
    const fields = new Map<string, Id<"queue">[]>();
    let read = 0;
    for await (const entry of ctx.db.query("queue")) {
      if (++read > LIMITS.sequencerListing) break;
      if (placing.has(entry._id)) continue;
      const ids = fields.get(entry.field) ?? [];
      fields.set(entry.field, ids);
      if (ids.length < limit) ids.push(entry._id);
    }
    return [...fields].map(([field, ids]) => ({ field, ids }));
  },
});

/** Mark the driver of `term` stopped, so the next push's wake starts another. */
export const stop = internalMutation({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver !== null && driver.term === term) await ctx.db.patch(driver._id, { running: false });
    return null;
  },
});

/**
 * Mark the stopped driver of `term` running again, for records queued before its stop; answers
 * false when a wake has started another term meanwhile, which places them instead.
 */
export const resume = internalMutation({
  args: { term: v.number() },
  returns: v.boolean(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term || driver.running) return false;
    await ctx.db.patch(driver._id, { running: true });
    return true;
  },
});

/** One batch of a field's sequencer chain, for its `drive` action. */
export const sequence = internalMutation({
  args: { field: v.string(), ids: v.array(v.id("queue")) },
  returns: v.null(),
  handler: async (ctx, { field, ids }) => {
    await new Batch(ctx).place(field, ids);
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
