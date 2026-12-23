import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/reads";

/** Row `n` of `run` holding `body`. */
export const insert = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => await ctx.db.insert("reads", { run, n, body }),
});

/** Rows `from` to `from + count` of `run`, each holding `x`. */
export const bulk = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number() },
  handler: async (ctx, { run, from, count }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("reads", { run, n, body: "x" });
    return null;
  },
});

/** Rewrites row `n` of `run`'s body. */
export const bump = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { body });
    return null;
  },
});

/** Rewrites row `id`'s body; refused on the deployment once another client deleted the row. */
export const edit = replicated.mutation({
  args: { id: v.id("reads"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
    return null;
  },
});

/** Deletes row `n` of `run`. */
export const remove = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.delete(row._id);
    return null;
  },
});

/**
 * Row `n` of `run` holding `body` unless the run holds one already: then no row, or with
 * `refuse` a refusal.
 */
export const claim = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string(), refuse: v.boolean() },
  handler: async (ctx, { run, n, body, refuse }) => {
    const held = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .first();
    if (held === null) return await ctx.db.insert("reads", { run, n, body });
    if (refuse) throw new ConvexError("taken");
    return null;
  },
});

/** Moves row `from` of `run` to `to`, out of any range reading `from`. */
export const shift = replicated.mutation({
  args: { run: v.string(), from: v.number(), to: v.number() },
  handler: async (ctx, { run, from, to }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", from))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { n: to });
    return null;
  },
});

/**
 * The head row `id` as an object the handler builds, beside its detail's body (row 1 of its run):
 * a value naming the head's `_id` that is no stored row, as an application's view of a record
 * joined with what it holds elsewhere is.
 */
export const view = replicated.query({
  args: { id: v.id("reads") },
  handler: async (ctx, { id }) => {
    const head = await ctx.db.get(id);
    if (head === null) return null;
    const detail = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", head.run).eq("n", 1))
      .unique();
    return { _id: head._id, run: head.run, detail: detail?.body ?? null };
  },
});

/** Every row of `run`, read with no index. */
export const all = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("reads")
      .filter((q) => q.eq(q.field("run"), run))
      .collect(),
});

/** The marker row 2 of `run`'s body, refused while it is absent. */
export const gated = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const marker = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 2))
      .unique();
    if (marker === null) throw new ConvexError("gated");
    return marker.body;
  },
});

/** The first rows of `run` by `n`, which keep them held on a device watching it. */
export const listed = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(16),
});

/** Row `id` as stored. */
export const row = replicated.query({
  args: { id: v.id("reads") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** The rows of `run` below `n` 10, which a row shifted to 10 or past leaves. */
export const under = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).lt("n", 10))
      .collect(),
});

/** The first page of `run`'s rows below `n` 10, returned as the page's array and not its result. */
export const paged = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).lt("n", 10))
        .paginate({ cursor: null, numItems: 16 })
    ).page,
});

/** Refused while row `n` of `run` exists; its write moving the row away lifts the refusal. */
export const blocked = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .first();
    if (row !== null) throw new ConvexError("blocked");
    return "clear";
  },
});

/**
 * Whether row `n` of `run` exists, the row itself never returned: the device holds no query that
 * returns it, so its answer discloses the boolean alone (docs/spec/sync/pages.yaml, Unreturned).
 */
export const exists = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) =>
    (await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .first()) !== null,
});

/**
 * `"off"` until row 0 of `run` holds `on`, then how many of `run`'s rows from `n` 5 stand, none
 * returned: a write of row 0 turns the run to a range a run before it never read.
 */
export const flagged = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const flag = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (flag?.body !== "on") return "off";
    return (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).gte("n", 5))
        .take(16)
    ).length;
  },
});

/**
 * Row 0 of `run` whole, and how many of `run`'s rows from `n` 5 stand once it holds `on`, 0 before:
 * a write of row 0 turns the run to a range a run before it never read.
 */
export const counted = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const flag = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (flag?.body !== "on") return { flag, count: 0 };
    const count = (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).gte("n", 5))
        .take(16)
    ).length;
    return { flag, count };
  },
});

/** As `counted`, refused once row 0 holds `on` and no row from `n` 5 stands. */
export const counting = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const flag = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (flag?.body !== "on") return { flag, count: 0 };
    const count = (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).gte("n", 5))
        .take(16)
    ).length;
    if (count === 0) throw new ConvexError("uncounted");
    return { flag, count };
  },
});

/** The newest row of `run` by `n`, read and then refused, so each insert reruns it over another
 * row. */
export const thrown = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .order("desc")
      .first();
    throw new ConvexError(row === null ? "empty" : "thrown");
  },
});

/** Whether `run` has a row among its first ten, none returned. */
export const any = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(10)
    ).length > 0,
});

/** Row `n` of `run` whole, or only its `_id` and body once that body is `short`. */
export const shaped = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null || row.body !== "short") return row;
    return { _id: row._id, body: row.body };
  },
});

/** How many of the first `count` rows of `run` exist. */
export const heavy = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) =>
    (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(count)
    ).length,
});
