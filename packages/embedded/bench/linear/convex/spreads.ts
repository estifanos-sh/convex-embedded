import { v } from "convex/values";

import { replicated } from "./_embedded/spreads";

// The `spread` product check (`bench/spread.ts`): blocks shaped as the notes demo's, whose
// document fields each write spreads back as its handler read them, as plain Convex code does.

/** Row `n` of `run`, and a child of it its children list holds. */
export const seed = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const parent = await ctx.db.insert("spreads", {
      run,
      content: { text: "", marks: [] },
      children: {},
      nested: { inner: { n }, items: [{ n }] },
      props: { url: "image" },
    });
    const child = await ctx.db.insert("spreads", {
      run,
      content: { text: "", marks: [] },
      children: {},
      nested: {},
      props: {},
    });
    const row = await ctx.db.get(parent);
    if (row === null) throw new Error(`no spreads row ${parent}`);
    await ctx.db.patch(parent, {
      children: { ...row.children, blocks: [...(row.children.blocks ?? []), child] },
    });
    return parent;
  },
});

/** A new child of `run`'s first row, appended to its children as that row was read. */
export const place = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const parent = await ctx.db
      .query("spreads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (parent === null) throw new Error(`no spreads row for ${run}`);
    const child = await ctx.db.insert("spreads", {
      run,
      content: { text: "", marks: [] },
      children: {},
      nested: {},
      props: { url: "image" },
    });
    const row = await ctx.db.get(parent._id);
    if (row === null) throw new Error(`no spreads row ${parent._id}`);
    await ctx.db.patch(parent._id, {
      children: { ...row.children, blocks: [...(row.children.blocks ?? []), child] },
    });
    return null;
  },
});

/**
 * Types `text` into every row of `run`, spreading each document field back as it was read, by
 * the query and by a point read.
 */
export const spread = replicated.mutation({
  args: { run: v.string(), text: v.string(), stamp: v.number() },
  handler: async (ctx, { run, text, stamp }) => {
    const rows = await ctx.db
      .query("spreads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows) {
      const block = await ctx.db.get(row._id);
      if (block === null) throw new Error(`no spreads row ${row._id}`);
      await ctx.db.patch(row._id, {
        content: { text: `${row.content.text}${text}`, marks: [] },
        children: { ...block.children, stamp },
        nested: { ...row.nested },
      });
    }
    return null;
  },
});

/** The rows of `run` as their handler reads them. */
export const rows = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("spreads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

export const experimental_reuseContext = true;
