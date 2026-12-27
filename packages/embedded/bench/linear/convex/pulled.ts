import { paginationOptsValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/pulled";

export const seed = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number(), bytes: v.number() },
  handler: async (ctx, { run, from, count, bytes }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("pulled", { run, n, body: `${n}:`.padEnd(bytes, "x") });
    return null;
  },
});

export const set = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const row = await ctx.db
      .query("pulled")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { body });
    return null;
  },
});

export const rows = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("pulled")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/**
 * `rows` of `run`, whose pieces past the first throw once `run:gate`'s row 0 says `throw`: a split
 * page's later piece refused while its first piece answers.
 */
export const pieces = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const gate = await ctx.db
      .query("pulled")
      .withIndex("by_run", (q) => q.eq("run", `${run}:gate`).eq("n", 0))
      .unique();
    if (paginationOpts.cursor !== null && gate?.body === "throw")
      throw new ConvexError({ code: "PIECE", message: "a later piece refused" });
    return await ctx.db
      .query("pulled")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
  },
});

/**
 * Row 0 of `run`, whose body gates it: `spin` runs its isolate past Convex's user timeout and
 * `system` past its system timeout, neither of which a handler or its caller can catch.
 */
export const gated = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("pulled")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (row?.body === "spin") while (row.body === "spin");
    if (row?.body === "system")
      while (row.body === "system")
        await ctx.db
          .query("pulled")
          .withIndex("by_run", (q) => q.eq("run", ""))
          .first();
    return row;
  },
});

export const experimental_reuseContext = true;
