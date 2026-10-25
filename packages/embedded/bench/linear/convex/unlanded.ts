import { ConvexError, v } from "convex/values";

import { replicated } from "./embeddedTransport/unlanded.replicated";

/** Row `n` of `run` as a detail view shows it, or `null`. */
export const row = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) =>
    await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique(),
});

/**
 * Row `n` of `run` as a list view shows it, or `null`: a value the handler builds around the row,
 * which discloses the row's id, `n` and body but not the row itself.
 */
export const shown = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    return row === null ? null : { _id: `${row._id}`, n: row.n, body: `${row.body}` };
  },
});

/** Rewrites the body of the row `id` names, refused as an application refuses a missing row. */
export const stamp = replicated.mutation({
  args: { id: v.id("watch"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    const held = await ctx.db.get(id);
    if (held === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await ctx.db.patch(id, { body });
    return null;
  },
});

/** Rewrites the body of the row `id` names without reading it. */
export const blind = replicated.mutation({
  args: { id: v.id("watch"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
    return null;
  },
});

/** Rewrites row `n` of `run`'s body, found by its index, refused when the lookup finds none. */
export const touch = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const held = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (held === null) throw new ConvexError({ code: "NOT_FOUND", n });
    await ctx.db.patch(held._id, { body });
    return null;
  },
});

/** Refuses every call, as an application refuses what its arguments do not allow. */
export const refuse = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (_ctx, { run, n }) => {
    throw new ConvexError({ code: "REFUSED", run, n });
  },
});
