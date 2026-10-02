import { v } from "convex/values";

import { mutation, query } from "./_generated/server";

export const record = mutation({
  args: { kind: v.string() },
  handler: async (ctx, { kind }) => {
    await ctx.db.insert("events", { kind, at: Date.now() });
  },
});

export const count = query({
  args: {},
  handler: async (ctx) => (await ctx.db.query("events").collect()).length,
});
