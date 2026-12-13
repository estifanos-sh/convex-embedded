import { makeFunctionReference } from "convex/server";
import { v, type GenericId } from "convex/values";

import { local } from "../convex/_embedded/local";

/** A year out, so a scheduled job stays pending for the whole of a gate. */
const FAR = 31_536_000_000;

const insert = makeFunctionReference<"mutation">("local/shapes:insert");
const point = makeFunctionReference<"query">("local/shapes:point");

export const jobNoop = local.mutation({
  args: {},
  handler: () => null,
});

/** Schedules `n` jobs of `jobNoop`, answering the id of the last. */
export const jobsSchedule = local.mutation({
  args: { n: v.number() },
  handler: async (ctx, { n }): Promise<GenericId<"_scheduled_functions"> | null> => {
    let last: GenericId<"_scheduled_functions"> | null = null;
    for (let at = 0; at < n; at += 1) {
      last = await ctx.scheduler.runAfter(FAR, "local/jobs:jobNoop", {});
    }
    return last;
  },
});

/** Cancels the job `id`. */
export const jobCancel = local.mutation({
  args: { id: v.id("_scheduled_functions") },
  handler: async (ctx, { id }) => {
    await ctx.scheduler.cancel(id);
    return null;
  },
});

/** The name of the job `id`, read as a point. */
export const jobGet = local.query({
  args: { id: v.id("_scheduled_functions") },
  handler: async (ctx, { id }) =>
    (await ctx.db.system.get("_scheduled_functions", id))?.name ?? null,
});

/** How many jobs the first of the table's rows is, which is one. */
export const jobsFirst = local.query({
  args: {},
  handler: async (ctx) => (await ctx.db.system.query("_scheduled_functions").take(1)).length,
});

/**
 * The jobs each bounded range of the jobs table holds past job `id`'s creation, before any job's,
 * and at its creation from either end, a row of each at most: `[0, 0, 0, 1, 1]`.
 */
export const jobsRanged = local.query({
  args: { id: v.id("_scheduled_functions") },
  handler: async (ctx, { id }) => {
    const job = await ctx.db.system.get("_scheduled_functions", id);
    if (job === null) return null;
    const at = job._creationTime;
    const jobs = () => ctx.db.system.query("_scheduled_functions");
    const ranges = [
      jobs().withIndex("by_creation_time", (q) => q.gt("_creationTime", at)),
      jobs().withIndex("by_creation_time", (q) => q.lt("_creationTime", 0)),
      jobs()
        .withIndex("by_creation_time", (q) => q.lt("_creationTime", 0))
        .order("desc"),
      jobs().withIndex("by_creation_time", (q) => q.gte("_creationTime", at)),
      jobs()
        .withIndex("by_creation_time", (q) => q.lte("_creationTime", at))
        .order("desc"),
    ];
    const counts: number[] = [];
    for (const range of ranges) counts.push((await range.take(1)).length);
    return counts;
  },
});

/** Schedules `local/shapes:overwrite` of row `n` of `run` at once, its body stamped `7:`. */
export const jobsOverwrite = local.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    await ctx.scheduler.runAfter(0, "local/shapes:overwrite", {
      run,
      n,
      times: 1,
      stamp: 7,
      bytes: 8,
    });
    return null;
  },
});

/** Schedules `local/shapes:insert` of row `n` of `run` at once: each run that commits adds a row. */
export const jobsInsert = local.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    await ctx.scheduler.runAfter(0, "local/shapes:insert", { run, from: n, count: 1, bytes: 8 });
    return null;
  },
});

/**
 * Inserts row `n` of `run`, then reads it: an action's run writes before it reads, so a run a
 * failed read ended has left its row, and a second run would leave two.
 */
export const jobAct = local.action({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }): Promise<null> => {
    await ctx.runMutation(insert, { run, from: n, count: 1, bytes: 8 });
    await ctx.runQuery(point, { run, n });
    return null;
  },
});

/** Schedules the action `jobAct` of row `n` of `run` at once. */
export const jobsAct = local.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    await ctx.scheduler.runAfter(0, "local/jobs:jobAct", { run, n });
    return null;
  },
});
