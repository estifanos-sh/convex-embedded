import { v } from "convex/values";

import { internal } from "./_generated/api";
import { LIMITS } from "../lib/limits";
import { Detached } from "./sequenced/detached";
import { Driver, listingValidator } from "./sequenced/driver";
import { handlesValidator } from "./sequenced/handles";
import { Stamp } from "./stamp";
import { internalAction, internalMutation, internalQuery } from "./server";
import type { Component } from "../../../../docs/engineering/size.yaml";
import type {
  Driver as DriverLaw,
  Lead as LeadLaw,
  Seeded as SeededLaw,
  Wake as WakeLaw,
  Window as WindowLaw,
} from "../../../../docs/spec/fields/sequencer.yaml";

/**
 * The sequencer's jobs, which place records only by calling `sequencer.sequence`: the driver's
 * term, which one action runs to place every field's queue in batches, started by a push's wake
 * and stopped, resumed and relayed, and the detached pass's slices. They live apart from the
 * merge engine, so each call evaluates only what it runs ({@link Component}).
 */

/**
 * A push's wake: start the sequencer driver unless it runs with the push's search handles, as its
 * own snapshot shows them ({@link WakeLaw}), placing the first field it lists itself and starting
 * a term for what that leaves ({@link LeadLaw}); the driver reads every queue before it stops, so a
 * record queued while it ran is placed by it. A driver running with other handles, a deploy's
 * before it, may name functions the app no longer has: the wake starts the next term with its
 * own, and the older term starts no batch past its next list, its stop, resume and relay void. A
 * wake reads no queue in its own transaction (`Driver.wake`). See {@link DriverLaw}.
 */
export const wake = internalMutation({
  args: { handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { handles }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await Driver.wake(ctx, handles);
    return null;
  },
});

/**
 * Whether a device call with `handles` has a term to start while records are queued
 * (`Driver.due`), on the stale view the call reads it on.
 */
export const due = internalQuery({
  args: { handles: handlesValidator },
  returns: v.boolean(),
  handler: async (ctx, { handles }) => await Driver.due(ctx.db, handles),
});

/** Whether a driver runs with `handles` on `snap` ({@link WakeLaw}), else its first listing ({@link SeededLaw}). */
export const driving = internalQuery({
  args: { handles: v.optional(handlesValidator) },
  returns: v.object({ live: v.boolean(), snap: v.int64(), listing: v.optional(listingValidator) }),
  handler: async (ctx, { handles }) => {
    const live = await Driver.live(ctx.db, handles);
    const snap = ctx.meta.getSnapshotTs();
    if (live) return { live, snap };
    const { sequencerBatch, sequencerRunning } = LIMITS;
    return {
      live,
      snap,
      listing: await Driver.list(ctx.db, sequencerBatch, sequencerRunning, [], [], undefined),
    };
  },
});

/** A device call's handles start a term when `wake`, and run what refused ones left (`Driver.revive`). */
export const revive = internalMutation({
  args: { handles: v.optional(handlesValidator), wake: v.boolean() },
  returns: v.null(),
  handler: async (ctx, { handles, wake }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await Driver.revive(ctx, handles, wake);
    return null;
  },
});

export const drive = internalAction({
  args: {
    term: v.number(),
    handles: v.optional(handlesValidator),
    listing: v.optional(listingValidator),
    from: v.optional(v.string()),
  },
  returns: v.null(),
  handler: async (ctx, { term, handles, listing, from }) => {
    await new Driver(ctx, term, handles, listing, from).run();
    return null;
  },
});

/** Hand the term and its cursor ({@link WindowLaw}) to a fresh `drive`, its job kept for a wake. */
export const relay = internalMutation({
  args: { term: v.number(), handles: v.optional(handlesValidator), from: v.optional(v.string()) },
  returns: v.null(),
  handler: async (ctx, { term, handles, from }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term) return null;
    const job = await ctx.scheduler.runAfter(0, internal.jobs.drive, {
      term,
      ...(handles === undefined ? {} : { handles }),
      ...(from === undefined ? {} : { from }),
    });
    await ctx.db.patch(driver._id, { job });
    return null;
  },
});

/** The next fields' batches (`Driver.list`) and the driver's current term, for a driver of that term. */
export const queued = internalQuery({
  args: {
    limit: v.number(),
    fields: v.number(),
    running: v.array(v.string()),
    resting: v.array(v.id("queue")),
    from: v.optional(v.string()),
  },
  returns: v.object({ term: v.number(), listing: listingValidator }),
  handler: async (ctx, { limit, fields, running, resting, from }) => {
    const listing = await Driver.list(ctx.db, limit, fields, running, resting, from);
    const driver = await ctx.db.query("sequencers").first();
    return { term: driver?.term ?? 0, listing };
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

/** One slice of a detached field's collection (`Detached`). */
export const reap = internalMutation({
  args: { field: v.string(), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { field, handles }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Detached(ctx, handles).step(field);
    return null;
  },
});

export const experimental_reuseContext = true;
