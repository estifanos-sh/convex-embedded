import { v } from "convex/values";

import { replicated } from "./embedded";

export const generateUploadUrl = replicated.mutation({
  args: {},
  returns: v.string(),
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});
