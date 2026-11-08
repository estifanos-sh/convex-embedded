import { v } from "convex/values";

import { local } from "../convex/embedded.generated";

/** How many of the run's `nests` rows the store holds. */
export const held = local.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("nests")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).length,
});
