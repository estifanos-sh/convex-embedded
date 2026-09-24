import { v } from "convex/values";

import { local } from "../convex/embedded.generated";

export const checkDocuments = local.internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.db.query("documents").first();
    return null;
  },
});

export const setup = local.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.runMutation(checkDocuments, {});
    return null;
  },
});

export const failingSetup = local.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.runMutation(checkDocuments, {});
    throw new Error("browser setup failed");
  },
});

export const otherSetup = local.internalAction({
  args: {},
  returns: v.null(),
  handler: () => null,
});
