import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./_embedded/deferred";
import "./calls";
import type { Cancel } from "../../../../../docs/spec/mutations/scheduler.yaml";

/**
 * The `hosted schedule` gate (`crates/bench/src/scale/device.rs`): a replicated mutation that
 * schedules a hosted one, and one that cancels it ({@link Cancel}).
 */

const ping = makeFunctionReference<"mutation", { run: string }>("deferredJobs:ping");
const misnamed = makeFunctionReference<"mutation", { run: string }>("deferredJobs:pong");

/** A row naming the job of the hosted `ping` it scheduled, or of a name no function has. */
export const defer = replicated.mutation({
  args: { run: v.string(), misnamed: v.optional(v.boolean()) },
  handler: async (ctx, { run, misnamed: wrong }) => {
    const job = await ctx.scheduler.runAfter(0, wrong === true ? misnamed : ping, { run });
    await ctx.db.insert("deferred", { run, job });
    return job;
  },
});

/** The row `defer` writes, with no job: what scheduling adds to it is `defer` less this. */
export const plain = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    await ctx.db.insert("deferred", { run });
    return null;
  },
});

export const cancel = replicated.mutation({
  args: { job: v.id("_scheduled_functions") },
  handler: async (ctx, { job }) => {
    await ctx.scheduler.cancel(job);
    return null;
  },
});

/** The job the run's row names, and the state the device holds it in. */
export const read = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("deferred")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row?.job === undefined) return null;
    const job = await ctx.db.system.get(row.job);
    return { job: row.job, state: job?.state.kind ?? null };
  },
});

/** The state the device holds `job` in. */
export const state = replicated.query({
  args: { job: v.id("_scheduled_functions") },
  handler: async (ctx, { job }) => (await ctx.db.system.get(job))?.state.kind ?? null,
});

/** A read of the deployment's own table, which a device refuses as the deployment does. */
export const logged = replicated.query({
  args: {},
  handler: async (ctx) => {
    // The replicated data model leaves the deployment's tables out, so the call goes untyped.
    const query: unknown = Reflect.get(ctx.db, "query");
    if (typeof query !== "function") return null;
    const range: unknown = Reflect.apply(query, ctx.db, ["deferredLog"]);
    if (typeof range !== "object" || range === null) return null;
    const first: unknown = Reflect.get(range, "first");
    if (typeof first !== "function") return null;
    const row: unknown = await Reflect.apply(first, range, []);
    return row === null ? null : "read";
  },
});
