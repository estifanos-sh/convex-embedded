import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local";

export const insert = local.mutation({
  args: { run: v.string(), from: v.number(), count: v.number(), bytes: v.number() },
  handler: async (ctx, { run, from, count, bytes }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("shapeLocal", { run, n, body: `${n}:`.padEnd(bytes, "x") });
    return null;
  },
});

export const overwrite = local.mutation({
  args: { run: v.string(), n: v.number(), times: v.number(), stamp: v.number(), bytes: v.number() },
  handler: async (ctx, { run, n, times, stamp, bytes }) => {
    const row = await ctx.db
      .query("shapeLocal")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) return null;
    for (let at = 0; at < times; at += 1)
      await ctx.db.patch(row._id, { body: `${stamp + at}:`.padEnd(bytes, "x") });
    return null;
  },
});

export const remove = local.mutation({
  args: { run: v.string(), from: v.number(), count: v.number() },
  handler: async (ctx, { run, from, count }) => {
    const rows = await ctx.db
      .query("shapeLocal")
      .withIndex("by_run", (q) =>
        q
          .eq("run", run)
          .gte("n", from)
          .lt("n", from + count),
      )
      .collect();
    for (const row of rows) await ctx.db.delete(row._id);
    return null;
  },
});

export const point = local.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) =>
    await ctx.db
      .query("shapeLocal")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique(),
});

export const page = local.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("shapeLocal")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/** `page` but its `pageStatus` and `splitCursor`, left out as Convex lets a handler return. */
export const omitted = local.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const { page, isDone, continueCursor } = await ctx.db
      .query("shapeLocal")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { page, isDone, continueCursor };
  },
});
