import { v } from "convex/values";

import { replicated } from "./embedded";

/** `count` rows of `run`, each body `bytes` long. */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number(), bytes: v.number() },
  handler: async (ctx, { run, count, bytes }) => {
    for (let n = 0; n < count; n += 1)
      await ctx.db.insert("watch", { run, n, body: `${n}:`.padEnd(bytes, "x") });
    return null;
  },
});

/** Rewrites row `n` of `run`'s body. */
export const bump = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { body });
    return null;
  },
});

/** The rows of `run` with `lo <= n < hi`. */
export const window = replicated.query({
  args: { run: v.string(), lo: v.number(), hi: v.number() },
  handler: async (ctx, { run, lo, hi }) =>
    await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", lo).lt("n", hi))
      .collect(),
});
