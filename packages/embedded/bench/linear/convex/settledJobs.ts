import { internalMutationGeneric } from "convex/server";
import { v } from "convex/values";

/**
 * The hosted follow-up `settled:approve` schedules, as an application's trigger rewrites the row
 * it just wrote: the deployment writes the row again after the device's write settled.
 */
export const touch = internalMutationGeneric({
  args: { id: v.id("parents") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row !== null) await ctx.db.patch(id, { touched: (row.touched ?? 0) + 1 });
    return null;
  },
});
