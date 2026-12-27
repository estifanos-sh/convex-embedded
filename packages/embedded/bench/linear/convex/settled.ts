import { makeFunctionReference } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/settled";

const touch = makeFunctionReference<"mutation", { id: string }>("settledJobs:touch");

/** Rows `0` to `count` of `run`, each `pending`. */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    for (let n = 0; n < count; n += 1)
      await ctx.db.insert("parents", { run, n, status: "unapproved" });
    return null;
  },
});

/** Row `n` of `run`, `pending`. */
export const create = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) =>
    await ctx.db.insert("parents", { run, n, status: "unapproved" }),
});

/** Approves row `n` of `run`. */
export const approve = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", n });
    await ctx.db.patch(row._id, { status: "approved" });
    await ctx.scheduler.runAfter(0, touch, { id: row._id });
    return null;
  },
});

/** A note on `parent`, refused as an application refuses a parent its lookup cannot find. */
export const note = replicated.mutation({
  args: { parent: v.id("parents"), body: v.string() },
  handler: async (ctx, { parent, body }) => {
    const held = await ctx.db.get(parent);
    if (held === null) throw new ConvexError({ code: "NOT_FOUND", parent });
    return await ctx.db.insert("children", { run: held.run, parent, body });
  },
});

/** A child of `run` under its first parent, its body the status that parent holds, naming as `also`
 * its first `count` parents, or the first alone `count` times. */
export const crowd = replicated.mutation({
  args: { run: v.string(), count: v.number(), distinct: v.boolean() },
  handler: async (ctx, { run, count, distinct }) => {
    const held = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(distinct ? count : 1);
    const [first] = held;
    if (first === undefined) throw new ConvexError({ code: "NOT_FOUND", run });
    const also = distinct
      ? held.map((row) => row._id)
      : Array.from({ length: count }, () => first._id);
    await ctx.db.insert("children", { run, parent: first._id, body: first.status, also });
    return null;
  },
});

/** Files child `child` under a new parent, row `n` of its run, inserted in the same mutation. */
export const adopt = replicated.mutation({
  args: { child: v.id("children"), n: v.number() },
  handler: async (ctx, { child, n }) => {
    const held = await ctx.db.get(child);
    if (held === null) throw new ConvexError({ code: "NOT_FOUND", child });
    const parent = await ctx.db.insert("parents", { run: held.run, n, status: "unapproved" });
    await ctx.db.patch(child, { parent });
    return parent;
  },
});

/** Rewrites child `child`'s body, refused once row `n` of `run` holds a `reads` row. */
export const mark = replicated.mutation({
  args: { child: v.id("children"), body: v.string(), run: v.string(), n: v.number() },
  handler: async (ctx, { child, body, run, n }) => {
    await ctx.db.patch(child, { body });
    const taken = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .first();
    if (taken !== null) throw new ConvexError("taken");
    return null;
  },
});

/** The children of `run`, whichever parent each is filed under. */
export const kin = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (await ctx.db.query("children").collect()).filter((row) => row.run === run),
});

/** Each child of `run` with the `n` of the parent its field names, `null` where that names none. */
export const followed = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = [];
    for (const { _id, run: held, parent } of await ctx.db.query("children").collect())
      if (held === run) rows.push({ _id, parent, n: (await ctx.db.get(parent))?.n ?? null });
    return rows;
  },
});

/** The parents of `run` in `n` order. */
export const parents = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/** The notes on `parent`, each as a list shows it: a value built around the row. */
export const notes = replicated.query({
  args: { parent: v.id("parents") },
  handler: async (ctx, { parent }) =>
    (
      await ctx.db
        .query("children")
        .withIndex("by_parent", (q) => q.eq("parent", parent))
        .collect()
    ).map((row) => ({ ...row, body: `${row.body}` })),
});

/** Row `n` of `run` as a detail view shows the row a list links to: a value built around it. */
export const one = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    return row === null ? null : { _id: `${row._id}`, n: row.n, status: `${row.status}` };
  },
});

/**
 * The parents of `run` as a list view shows them: values the handler builds around each row,
 * which the deployment's retained result holds whole rather than the rows themselves.
 */
export const shown = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("parents")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).map((row) => ({ _id: `${row._id}`, n: row.n, status: `${row.status}` })),
});

/** Publishes `run`'s feed under a fresh `token`, as a calendar link is published or rotated. */
export const publish = replicated.mutation({
  args: { run: v.string(), token: v.string() },
  handler: async (ctx, { run, token }) => {
    const feed = await ctx.db
      .query("feeds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .unique();
    if (feed === null) await ctx.db.insert("feeds", { run, token });
    else await ctx.db.patch(feed._id, { token });
    return null;
  },
});

/** Takes `run`'s feed down. */
export const unpublish = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const feed = await ctx.db
      .query("feeds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .unique();
    if (feed !== null) await ctx.db.delete(feed._id);
    return null;
  },
});

/** `run`'s feed as its link shows it, or `null` while none is published. */
export const feed = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const feed = await ctx.db
      .query("feeds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .unique();
    return feed === null ? null : { path: `/calendar/${feed.token}` };
  },
});

export const experimental_reuseContext = true;
