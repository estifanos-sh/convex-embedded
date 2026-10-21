import { internalMutationGeneric } from "convex/server";
import { v } from "convex/values";

/**
 * The hosted mutation `deferred:defer` schedules: the device names it and never runs it
 * (docs/laws/settlement.md, Scheduled functions).
 */
export const ping = internalMutationGeneric({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    await ctx.db.insert("deferredLog", { run });
    return null;
  },
});
