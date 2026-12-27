import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/refs";

/** Row `n` of `run`, naming nothing. */
export const insert = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => await ctx.db.insert("refs", { run, n }),
});

/**
 * Row `n` of `run`, naming the row `ref` as a plain string, refused as an application refuses an
 * id its lookup cannot find.
 */
export const keep = replicated.mutation({
  args: { run: v.string(), n: v.number(), ref: v.string() },
  handler: async (ctx, { run, n, ref }) => {
    const id = ctx.db.normalizeId("refs", ref);
    if (id === null || (await ctx.db.get(id)) === null)
      throw new ConvexError({ code: "NOT_FOUND", ref });
    return await ctx.db.insert("refs", { run, n, ref });
  },
});

/** The rows of `run` in `n` order. */
export const list = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("refs")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

export const experimental_reuseContext = true;
