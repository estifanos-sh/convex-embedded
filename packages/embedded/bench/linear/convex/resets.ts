import { makeFunctionReference, paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated, revisions } from "./_embedded/resets";

const history = revisions("kinds");

// The `reset` product check (`bench/reset.ts`): rows of every kind a reset clears the state of, and
// a device's and the deployment's reads of them.

/** What `value` holds under `key`, where it is an object. */
const named = (value: unknown, key: string): unknown =>
  typeof value === "object" && value !== null
    ? Object.entries(value).find(([name]) => name === key)?.[1]
    : undefined;

/**
 * `value` without the `_id` of any item or node inside it, a tree node naming its parent by the
 * parent's index among the nodes: a reset mints every `_id` again and leaves the values
 * (docs/spec/sync/reset.md, Ids), so a parent naming no node stays as it is.
 */
const strip = (value: unknown): unknown => {
  if (Array.isArray(value)) {
    const at = new Map<string, number>();
    value.forEach((item, position) => {
      const id = named(item, "_id");
      if (typeof id === "string") at.set(id, position);
    });
    return value.map((item) => {
      const out = strip(item);
      const parent = named(item, "parent");
      const position = typeof parent === "string" ? at.get(parent) : undefined;
      return position === undefined || typeof out !== "object" || out === null
        ? out
        : { ...out, parent: position };
    });
  }
  return typeof value === "object" && value !== null
    ? Object.fromEntries(
        Object.entries(value)
          .filter(([key]) => key !== "_id")
          .map(([key, inner]) => [key, strip(inner)]),
      )
    : value;
};

/**
 * Row `n` of `run`: `text` as its text, a count, a set, a map, a list of `items` items (two when
 * absent) and a tree of two nodes.
 */
export const seed = replicated.mutation({
  args: { run: v.string(), n: v.number(), text: v.string(), items: v.optional(v.number()) },
  handler: async (ctx, { run, n, text, items = 2 }) => {
    await ctx.db.insert("kinds", {
      run,
      text,
      rich: { text, marks: [] },
      count: n,
      set: [n],
      order: [],
      map: { a: n },
      nested: {
        list: Array.from({ length: items }, (_, at) => ({ n, v: at + 1 })),
        tree: [{ v: n }, { v: n + 1, parent: 0 }],
      },
      page: {},
    });
    return null;
  },
});

/** Marks the first scalar of row `n`'s rich text bold. */
export const mark = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const row = rows[n];
    if (row === undefined) throw new Error(`no kinds row ${n} for ${run}`);
    await ctx.db.patch(row._id, {
      rich: { text: row.rich.text, marks: [{ from: 0, to: 1, key: "bold", value: true }] },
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

/** {@link edit}, called from another replicated mutation, so the run joins it. */
export const nest = replicated.mutation({
  args: { run: v.string(), suffix: v.string() },
  handler: async (ctx, args) => {
    await ctx.runMutation(makeFunctionReference<"mutation">("resets:edit"), args);
    return null;
  },
});

/** Moves `run`'s first row to `to`, a write of its plain column alone. */
export const move = replicated.mutation({
  args: { run: v.string(), to: v.string() },
  handler: async (ctx, { run, to }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    await ctx.db.patch(row._id, { run: to });
    return null;
  },
});

/** Names in `nested.ids` of `run`'s first row a note it inserts, an id no call has read. */
export const link = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    const note = await ctx.db.insert("notes", {
      body: { text: "", marks: [] },
      plain: "",
      doc: {},
      run,
    });
    await ctx.db.patch(row._id, { nested: { ...row.nested, ids: [note] } });
    return note;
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
      rich: row.rich,
      count: row.count,
      set: row.set,
      map: row.map,
      list: (row.nested.list ?? []).map(({ n, v }) => ({ n, v })),
      tree: strip(row.nested.tree ?? []),
    }));
  },
});

/** The rows of `run` whole, which a device stores and `rows` then runs over offline. */
export const whole = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/** The texts of `run`'s rows a page at a time, as a paginated list reads them. */
export const texts = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map((row) => row.text) };
  },
});

/**
 * Appends `count` blocks to the page of row `n` of `run`, numbered from `from`: an odd one's text
 * `b`, an even one's empty.
 */
export const blocks = replicated.mutation({
  args: { run: v.string(), n: v.number(), from: v.number(), count: v.number() },
  handler: async (ctx, { run, n, from, count }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const row = rows[n];
    if (row === undefined) throw new Error(`no kinds row ${n} for ${run}`);
    const added = Array.from({ length: count }, (_, at) => ({
      type: `p${from + at}`,
      content: { text: (from + at) % 2 === 1 ? "b" : "", marks: [] },
    }));
    await ctx.db.patch(row._id, {
      page: { ...row.page, blocks: [...(row.page.blocks ?? []), ...added] },
    });
    return null;
  },
});

/** Makes the set of row `n` of `run` `set`. */
export const put = replicated.mutation({
  args: { run: v.string(), n: v.number(), set: v.array(v.number()) },
  handler: async (ctx, { run, n, set }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const row = rows[n];
    if (row === undefined) throw new Error(`no kinds row ${n} for ${run}`);
    await ctx.db.patch(row._id, { set });
    return null;
  },
});

/** Deletes row `n` of `run`. */
export const remove = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const row = rows[n];
    if (row === undefined) throw new Error(`no kinds row ${n} for ${run}`);
    await ctx.db.delete(row._id);
    return null;
  },
});

/** Appends `text` to the text of row `n` of `run`. */
export const append = replicated.mutation({
  args: { run: v.string(), n: v.number(), text: v.string() },
  handler: async (ctx, { run, n, text }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const row = rows[n];
    if (row === undefined) throw new Error(`no kinds row ${n} for ${run}`);
    await ctx.db.patch(row._id, { text: `${row.text}${text}` });
    return null;
  },
});

/** Sets `v` of the list item `item` of `run`'s first row, which it must hold. */
export const touch = replicated.mutation({
  args: { run: v.string(), item: v.string() },
  handler: async (ctx, { run, item }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    const list = row.nested.list ?? [];
    if (!list.some((held) => held._id === item)) throw new Error(`no list item ${item}`);
    await ctx.db.patch(row._id, {
      nested: {
        ...row.nested,
        list: list.map((held) => (held._id === item ? { ...held, v: 99 } : held)),
      },
    });
    return null;
  },
});

/** The list items of `run`'s first row, with their `_id`s. */
export const items = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    return row?.nested.list ?? [];
  },
});

/**
 * Each row of `run`: its id, its text's length and ends, its list's length, its count and set, and
 * its nested document and page as values, no item or node `_id`.
 */
export const sizes = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return rows.map((row) => ({
      id: row._id,
      text: row.text.length,
      ends: `${row.text.slice(0, 8)}${row.text.slice(-8)}`,
      list: (row.nested.list ?? []).length,
      count: row.count,
      set: row.set,
      nested: strip(row.nested),
      page: strip(row.page),
    }));
  },
});

/** The origin and code of each rejected revision of `run`'s first row, as the device keeps it. */
export const rejected = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) return [];
    const out: { origin: string; code: string | null }[] = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, row._id, { numItems: 256, cursor });
      for (const revision of listed.page)
        if (revision.origin === "rejected")
          out.push({ origin: revision.origin, code: revision.code ?? null });
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return out;
  },
});

export const experimental_reuseContext = true;
