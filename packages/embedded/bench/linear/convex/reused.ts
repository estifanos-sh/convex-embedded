import { internalMutationGeneric } from "convex/server";
import { v } from "convex/values";

export const set = internalMutationGeneric({
  args: { id: v.id("controlRows"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

export const experimental_reuseContext = true;
