import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./_embedded/shapes";

export const seed = replicated.mutation({
  args: { run: v.string(), n: v.number(), fields: v.any() },
  handler: async (ctx, { run, n, fields }) => {
    await ctx.db.insert("shapeRows", { run, n, fields });
    return null;
  },
});

export const set = replicated.mutation({
  args: { run: v.string(), n: v.number(), key: v.string(), value: v.any() },
  handler: async (ctx, { run, n, key, value }) => {
    const row = await ctx.db
      .query("shapeRows")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { fields: { ...row.fields, [key]: value } });
    return null;
  },
});

export const page = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("shapeRows")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

export const experimental_reuseContext = true;
