import { v } from "convex/values";

import { query } from "./_generated/server";

export const status = query({
  args: {},
  returns: v.object({
    class: v.union(v.literal("s16"), v.literal("s256"), v.literal("d1024"), v.literal("d2048")),
    name: v.string(),
    region: v.union(v.string(), v.null()),
  }),
  handler: async (ctx) => await ctx.meta.getDeploymentMetadata(),
});
