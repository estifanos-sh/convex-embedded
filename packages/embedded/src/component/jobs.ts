import { v } from "convex/values";

import { internal } from "./_generated/api";
import type { Id } from "./_generated/dataModel";
import { Detached } from "./sequenced/detached";
import { Driver, type Listing } from "./sequenced/driver";
import { handlesValidator } from "./sequenced/handles";
import { Stamp } from "./stamp";
import { internalAction, internalMutation, internalQuery } from "./server";
import type { Component } from "../../../../docs/engineering/size.yaml";
import type {
  Driver as DriverLaw,
  Wake as WakeLaw,
} from "../../../../docs/spec/fields/sequencer.yaml";

/**
 * The sequencer's jobs that place no record: the driver's term, which one action runs to place
 * every field's queue in batches, started by a push's wake and stopped, resumed and relayed, and
 * the detached pass's slices. They live apart from the merge engine, so each call evaluates only
 * what it runs ({@link Component}).
 */

/**
 * A push's wake: start the sequencer driver unless it runs with the push's search handles, as its
 * own snapshot shows them ({@link WakeLaw}); the driver reads every queue before it stops, so a
 * record queued while it ran is placed by it. A driver running with other handles, a deploy's
 * before it, may name functions the app no longer has: the wake starts the next term with its
 * own, and the older term starts no batch past its next list, its stop, resume and relay void. A
 * wake reads no queue (`Driver.wake`). See {@link DriverLaw}.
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

/** Whether a driver runs with `handles` and its job lives, on the snapshot `snap` ({@link WakeLaw}). */
export const driving = internalQuery({
  args: { handles: v.optional(handlesValidator) },
  returns: v.object({ live: v.boolean(), snap: v.int64() }),
  handler: async (ctx, { handles }) => ({
    live: await Driver.live(ctx.db, handles),
    snap: ctx.meta.getSnapshotTs(),
  }),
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
  args: { term: v.number(), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { term, handles }) => {
    await new Driver(ctx, term, handles).run();
    return null;
  },
});

/** Hand the driver's term to a fresh `drive`, recording its job so a wake can tell it lives. */
export const relay = internalMutation({
  args: { term: v.number(), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { term, handles }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term) return null;
    const job = await ctx.scheduler.runAfter(0, internal.jobs.drive, {
      term,
      ...(handles === undefined ? {} : { handles }),
    });
    await ctx.db.patch(driver._id, { job });
    return null;
  },
});

/**
 * Every field's oldest `limit` queued records, in arrival order, but those of the batches `after`
 * (placed, or being placed as this reads), and the driver's current term: the next batch of each,
 * for a driver of that term. A `resting` record (one whose batch of one lost to contention, or
 * whose refusal failed) holds its field: nothing at or after it is listed, so no later record of
 * the field is placed ahead of it. The `by_field` index is skipped from field to field, each
 * queue document read once, so a listing reads the ids it hands out and those of `after` it
 * passes, never a hot field's backlog.
 */
export const queued = internalQuery({
  args: { limit: v.number(), after: v.array(v.id("queue")), resting: v.array(v.id("queue")) },
  returns: v.object({
    term: v.number(),
    listing: v.array(v.object({ field: v.string(), ids: v.array(v.id("queue")) })),
  }),
  handler: async (ctx, { limit, after, resting }) => {
    const placing = new Set<string>(after);
    const held = new Set<string>(resting);
    const listing: Listing = [];
    let head = await ctx.db.query("queue").withIndex("by_field").first();
    while (head !== null) {
      const { field, _id: first, _creationTime: since } = head;
      const ids: Id<"queue">[] = [];
      const holds = held.has(first);
      if (!holds && !placing.has(first)) ids.push(first);
      if (!holds && ids.length < limit) {
        const rest = ctx.db
          .query("queue")
          .withIndex("by_field", (q) => q.eq("field", field).gt("_creationTime", since));
        for await (const entry of rest) {
          if (held.has(entry._id)) break;
          if (placing.has(entry._id)) continue;
          ids.push(entry._id);
          if (ids.length >= limit) break;
        }
      }
      if (ids.length > 0) listing.push({ field, ids });
      head = await ctx.db
        .query("queue")
        .withIndex("by_field", (q) => q.gt("field", field))
        .first();
    }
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
