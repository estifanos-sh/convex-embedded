import { v } from "convex/values";

import { replicated } from "./embeddedTransport/refused.replicated";

/** `count` rows of `run` from `from` (0 unless named). */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number(), from: v.optional(v.number()) },
  handler: async (ctx, { run, count, from = 0 }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("refused", { run, n, body: `${n}` });
    return null;
  },
});

/** Rewrites row `n` of `run`'s body. */
export const set = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const row = await ctx.db
      .query("refused")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) return null;
    await ctx.db.patch(row._id, { body });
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
