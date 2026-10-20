import { v, type GenericId } from "convex/values";

import { local } from "../convex/embedded.generated";

/** A year out, so a scheduled job stays pending for the whole of a gate. */
const FAR = 31_536_000_000;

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
