import { v } from "convex/values";

import { replicated } from "./embeddedTransport/resets.replicated";

// The `reset` product check (`bench/reset.ts`): rows of every kind a reset clears the state of, and
// a device's and the deployment's reads of them.

/** `value` without the `_id` of any item or node inside it. */
const strip = (value: unknown): unknown =>
  Array.isArray(value)
    ? value.map(strip)
    : typeof value === "object" && value !== null
      ? Object.fromEntries(
          Object.entries(value)
            .filter(([key]) => key !== "_id")
            .map(([key, inner]) => [key, strip(inner)]),
        )
      : value;

/** Row `n` of `run`: `text` as its text, a count, a set, a map, a list and a tree of two nodes. */
export const seed = replicated.mutation({
  args: { run: v.string(), n: v.number(), text: v.string() },
  handler: async (ctx, { run, n, text }) => {
    await ctx.db.insert("kinds", {
      run,
      text,
      rich: { text: "", marks: [] },
      count: n,
      set: [n],
      map: { a: n },
      nested: {
        list: [
          { n, v: 1 },
          { n, v: 2 },
        ],
        tree: [{ v: n, children: [{ v: n + 1, children: [] }] }],
      },
      page: {},
    });
    return null;
  },
});

/** Appends `suffix` to the text of `run`'s first row. */
export const edit = replicated.mutation({
  args: { run: v.string(), suffix: v.string() },
  handler: async (ctx, { run, suffix }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    await ctx.db.patch(row._id, { text: `${row.text}${suffix}` });
    return null;
  },
});

/** The rows of `run` in the order they were written, as values: no item or node `_id`. */
export const rows = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return rows.map((row) => ({
      run: row.run,
      text: row.text,
      count: row.count,
      set: row.set,
      map: row.map,
      list: (row.nested.list ?? []).map(({ n, v }) => ({ n, v })),
      tree: strip(row.nested.tree ?? []),
    }));
  },
});
