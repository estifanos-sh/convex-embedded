import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local";

export const add = local.mutation({
  args: { title: v.string() },
  handler: async (ctx, { title }) => await ctx.db.insert("finds", { title }),
});

/** `n` rows titled `title`, in one mutation. */
export const addMany = local.mutation({
  args: { title: v.string(), n: v.number() },
  handler: async (ctx, { title, n }) => {
    for (let at = 0; at < n; at += 1) await ctx.db.insert("finds", { title });
    return null;
  },
});

/** A page of the rows `query` matches, best first, each by its creation time. */
export const searched = local.query({
  args: { query: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { query, paginationOpts }) => {
    const page = await ctx.db
      .query("finds")
      .withSearchIndex("search_title", (q) => q.search("title", query))
      .paginate(paginationOpts);
    return { ...page, page: page.page.map((row) => row._creationTime) };
  },
});

/** The creation time of every row, in creation order. */
export const times = local.query({
  args: {},
  handler: async (ctx) => (await ctx.db.query("finds").collect()).map((row) => row._creationTime),
});

/** The creation times each range of `by_creation_time` around `at` holds, in the order it reads them. */
export const ranged = local.query({
  args: { at: v.number() },
  handler: async (ctx, { at }) => {
    const rows = () => ctx.db.query("finds");
    const read = async (query: {
      collect(): Promise<{ _creationTime: number }[]>;
    }): Promise<number[]> => (await query.collect()).map((row) => row._creationTime);
    return {
      gt: await read(rows().withIndex("by_creation_time", (q) => q.gt("_creationTime", at))),
      gte: await read(rows().withIndex("by_creation_time", (q) => q.gte("_creationTime", at))),
      lt: await read(rows().withIndex("by_creation_time", (q) => q.lt("_creationTime", at))),
      lte: await read(rows().withIndex("by_creation_time", (q) => q.lte("_creationTime", at))),
      eq: await read(rows().withIndex("by_creation_time", (q) => q.eq("_creationTime", at))),
      gtDesc: await read(
        rows()
          .withIndex("by_creation_time", (q) => q.gt("_creationTime", at))
          .order("desc"),
      ),
      ltDesc: await read(
        rows()
          .withIndex("by_creation_time", (q) => q.lt("_creationTime", at))
          .order("desc"),
      ),
    };
  },
});

/** A page of the rows past `at`, each by its creation time. */
export const paged = local.query({
  args: { at: v.number(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { at, paginationOpts }) => {
    const page = await ctx.db
      .query("finds")
      .withIndex("by_creation_time", (q) => q.gt("_creationTime", at))
      .paginate(paginationOpts);
    return { ...page, page: page.page.map((row) => row._creationTime) };
  },
});

/** The id of every row. */
export const ids = local.query({
  args: {},
  handler: async (ctx) => (await ctx.db.query("finds").collect()).map((row) => row._id),
});

/** The ids each range of `by_id` around `at` holds, in the order it reads them. */
export const idRanged = local.query({
  args: { at: v.id("finds") },
  handler: async (ctx, { at }) => {
    const rows = () => ctx.db.query("finds");
    const read = async (query: { collect(): Promise<{ _id: string }[]> }): Promise<string[]> =>
      (await query.collect()).map((row) => row._id);
    return {
      all: await read(rows().withIndex("by_id")),
      allDesc: await read(rows().withIndex("by_id").order("desc")),
      gt: await read(rows().withIndex("by_id", (q) => q.gt("_id", at))),
      gte: await read(rows().withIndex("by_id", (q) => q.gte("_id", at))),
      lt: await read(rows().withIndex("by_id", (q) => q.lt("_id", at))),
      lte: await read(rows().withIndex("by_id", (q) => q.lte("_id", at))),
      eq: await read(rows().withIndex("by_id", (q) => q.eq("_id", at))),
      gtDesc: await read(
        rows()
          .withIndex("by_id", (q) => q.gt("_id", at))
          .order("desc"),
      ),
      ltDesc: await read(
        rows()
          .withIndex("by_id", (q) => q.lt("_id", at))
          .order("desc"),
      ),
    };
  },
});

/** A page of the rows past `at` in `by_id`, each by its id, ascending or descending. */
export const idPaged = local.query({
  args: { at: v.id("finds"), descending: v.boolean(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { at, descending, paginationOpts }) => {
    const page = await ctx.db
      .query("finds")
      .withIndex("by_id", (q) => (descending ? q.lt("_id", at) : q.gt("_id", at)))
      .order(descending ? "desc" : "asc")
      .paginate(paginationOpts);
    return { ...page, page: page.page.map((row) => row._id) };
  },
});

/**
 * Patches every second row, in descending id order, to `title`, and answers the titles a search of
 * `query` reads beside the titles the table holds.
 */
export const patched = local.mutation({
  args: { title: v.string(), query: v.string() },
  handler: async (ctx, { title, query }) => {
    const rows = await ctx.db.query("finds").collect();
    rows.sort((a, b) => (a._id < b._id ? 1 : a._id > b._id ? -1 : 0));
    const expected: string[] = [];
    for (const [at, row] of rows.entries()) {
      if (at % 2 === 0) {
        await ctx.db.patch(row._id, { title });
        expected.push(title);
      } else expected.push(row.title);
    }
    const found = await ctx.db
      .query("finds")
      .withSearchIndex("search_title", (q) => q.search("title", query))
      .collect();
    return { found: found.map((row) => row.title), expected };
  },
});
