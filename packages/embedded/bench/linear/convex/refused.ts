import { v } from "convex/values";

import { replicated } from "./_embedded/refused";

/** `count` rows of `run` from `from` (0 unless named), each body `size` characters when named. */
export const seed = replicated.mutation({
  args: {
    run: v.string(),
    count: v.number(),
    from: v.optional(v.number()),
    size: v.optional(v.number()),
  },
  handler: async (ctx, { run, count, from = 0, size }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("refused", {
        run,
        n,
        body: size === undefined ? `${n}` : "x".repeat(size),
      });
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

/** The rows of `run`, or the `count` of them from `from` when both are named. */
export const rows = replicated.query({
  args: { run: v.string(), from: v.optional(v.number()), count: v.optional(v.number()) },
  handler: async (ctx, { run, from, count }) =>
    await ctx.db
      .query("refused")
      .withIndex("by_run", (q) =>
        from === undefined || count === undefined
          ? q.eq("run", run)
          : q
              .eq("run", run)
              .gte("n", from)
              .lt("n", from + count),
      )
      .collect(),
});

export const experimental_reuseContext = true;
