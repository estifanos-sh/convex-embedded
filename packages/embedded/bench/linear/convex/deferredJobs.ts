import { internalMutationGeneric } from "convex/server";
import { v } from "convex/values";
import type { Pending } from "../../../../../docs/spec/mutations/scheduler.yaml";

/**
 * The hosted mutation `deferred:defer` schedules: the device names it and never runs it
 * ({@link Pending}).
 */
export const ping = internalMutationGeneric({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    await ctx.db.insert("deferredLog", { run });
    return null;
  },
});
