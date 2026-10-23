import { v } from "convex/values";

import { replicated } from "./embedded";

/** `count` rows of `run` from `from` (0 unless named), each keyed by its own `n`. */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number(), from: v.optional(v.number()) },
  handler: async (ctx, { run, count, from = 0 }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("refused", { run, n, key: `${n}`, body: `${n}` });
    return null;
  },
});

/** Rewrites row `n` of `run`: its key, its body, or both. */
export const set = replicated.mutation({
  args: {
    run: v.string(),
    n: v.number(),
    key: v.optional(v.union(v.string(), v.array(v.string()))),
    body: v.optional(v.string()),
  },
  handler: async (ctx, { run, n, key, body }) => {
    const row = await ctx.db
      .query("refused")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) return null;
    await ctx.db.patch(row._id, {
      ...(key === undefined ? {} : { key }),
      ...(body === undefined ? {} : { body }),
    });
    return null;
  },
});

/** The rows of `run`. */
export const rows = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("refused")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});
