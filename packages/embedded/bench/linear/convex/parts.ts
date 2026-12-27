import { v } from "convex/values";

import { replicated } from "./_embedded/parts";

// The `parts` product check (`bench/parts.ts`): a list whose value is past a Convex document's
// bytes while its JSON is inside the field bounds, so only its rendered parts hold it.

/** The run's row, its list empty. */
export const seed = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    await ctx.db.insert("parts", { run, doc: {} });
    return null;
  },
});

/** `count` items appended to the run's list, each `width` zeros. */
export const grow = replicated.mutation({
  args: { run: v.string(), count: v.number(), width: v.number() },
  handler: async (ctx, { run, count, width }) => {
    const row = await ctx.db
      .query("parts")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no parts row for ${run}`);
    const added = Array.from({ length: count }, () => ({
      n: Array.from({ length: width }, () => 0),
    }));
    await ctx.db.patch(row._id, { doc: { items: [...(row.doc.items ?? []), ...added] } });
    return null;
  },
});

export const rewrite = replicated.mutation({
  args: { run: v.string(), count: v.number(), width: v.number(), fill: v.number() },
  handler: async (ctx, { run, count, width, fill }) => {
    const row = await ctx.db
      .query("parts")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no parts row for ${run}`);
    const items = Array.from({ length: count }, (_, at) => ({
      n: Array.from({ length: width }, () => fill + at),
    }));
    await ctx.db.patch(row._id, { doc: { items } });
    return null;
  },
});

/** The run's row, whole. */
export const get = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("parts")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first(),
});

/** Item `at`'s first number set to `value`: one item of the list rewritten in place. */
export const poke = replicated.mutation({
  args: { run: v.string(), at: v.number(), value: v.number() },
  handler: async (ctx, { run, at, value }) => {
    const row = await ctx.db
      .query("parts")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no parts row for ${run}`);
    const items = (row.doc.items ?? []).map((item, index) =>
      index === at ? { ...item, n: [value, ...item.n.slice(1)] } : item,
    );
    await ctx.db.patch(row._id, { doc: { items } });
    return null;
  },
});

export const experimental_reuseContext = true;
