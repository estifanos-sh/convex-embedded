import { v } from "convex/values";

import { replicated } from "./embedded";

/** The most rows one search answers in the `search` check. */
const RESULTS = 25;

/** Title `n` of `run`, a row of its own, so each row's creation time is its own. */
export const seed = replicated.mutation({
  args: { run: v.string(), n: v.number(), title: v.string() },
  handler: async (ctx, { run, n, title }) => {
    await ctx.db.insert("titles", { run, n, title });
    return null;
  },
});

/** Every title of every run: a device holding them all ranks over what the deployment's index holds. */
export const list = replicated.query({
  args: {},
  handler: async (ctx) =>
    (await ctx.db.query("titles").collect()).map(({ run, n, title }) => ({ run, n, title })),
});

/** `remove` scalars at `pos` of title `id` replaced by `text`. */
export const edit = replicated.mutation({
  args: { id: v.id("titles"), pos: v.number(), remove: v.number(), text: v.string() },
  handler: async (ctx, { id, pos, remove, text }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`title ${id} not found`);
    const chars = Array.from(row.title);
    chars.splice(Math.min(pos, chars.length), remove, ...Array.from(text));
    await ctx.db.patch(id, { title: chars.join("") });
    return null;
  },
});

/** The titles of `run` that `query` matches, best first, each by its `n`. */
export const search = replicated.query({
  args: { run: v.string(), query: v.string() },
  handler: async (ctx, { run, query }) =>
    (
      await ctx.db
        .query("titles")
        .withSearchIndex("search_title", (q) => q.search("title", query).eq("run", run))
        .take(RESULTS)
    ).map(({ n, title }) => ({ n, title })),
});

/** The ids of the titles of `run`, by `n`. */
export const ids = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("titles")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).map(({ _id, title }) => ({ id: _id, title })),
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;
