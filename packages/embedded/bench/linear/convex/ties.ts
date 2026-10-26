import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./embeddedTransport/ties.replicated";

/** Row `n` of `run`, one transaction each, so each row's creation time is its own. */
export const insert = replicated.mutation({
  args: { run: v.string(), n: v.number(), text: v.string(), tag: v.string() },
  handler: async (ctx, args) => {
    await ctx.db.insert("ties", args);
    return null;
  },
});

/** Row `n` of `run` written again with `text`: a new revision, its creation time kept. */
export const touch = replicated.mutation({
  args: { run: v.string(), n: v.number(), text: v.string() },
  handler: async (ctx, { run, n, text }) => {
    const row = await ctx.db
      .query("ties")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { text });
    return null;
  },
});

/** Deletes row `n` of `run`. */
export const remove = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("ties")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.delete(row._id);
    return null;
  },
});

/** Every row of `run`, each by its `n` and creation time: what a device holds. */
export const rows = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("ties")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).map(({ n, _creationTime }) => ({ n, at: _creationTime })),
});

/** The rows of `run` that `query` matches (with `tag`, when named), best first, by `n`. */
export const search = replicated.query({
  args: { run: v.string(), query: v.string(), tag: v.optional(v.string()), limit: v.number() },
  handler: async (ctx, { run, query, tag, limit }) =>
    (
      await ctx.db
        .query("ties")
        .withSearchIndex("search_text", (q) =>
          tag === undefined
            ? q.search("text", query).eq("run", run)
            : q.search("text", query).eq("run", run).eq("tag", tag),
        )
        .take(limit)
    ).map(({ n }) => n),
});

/** One page of `search`, by `n`. */
export const page = replicated.query({
  args: { run: v.string(), query: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, query, paginationOpts }) => {
    const result = await ctx.db
      .query("ties")
      .withSearchIndex("search_text", (q) => q.search("text", query).eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map(({ n }) => n) };
  },
});
