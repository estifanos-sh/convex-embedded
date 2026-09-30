import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { mutation, query } from "./_generated/server";

const row = v.object({ key: v.number(), body: v.string(), team: v.optional(v.string()) });

/** Inserts `rows` in order. */
export const insert = mutation({
  args: { rows: v.array(row) },
  handler: async (ctx, { rows }) => {
    for (const note of rows) await ctx.db.insert("notes", note);
  },
});

/** The keys of the notes a search finds, in relevance order. */
export const find = query({
  args: { query: v.string(), team: v.optional(v.union(v.string(), v.null())) },
  handler: async (ctx, { query: text, team }) => {
    const found = await ctx.db
      .query("notes")
      .withSearchIndex("search_body", (q) =>
        team === undefined
          ? q.search("body", text)
          : q.search("body", text).eq("team", team ?? undefined),
      )
      .take(1024);
    return found.map((note) => note.key);
  },
});

/** A page of every note, in creation order. */
export const all = query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const page = await ctx.db.query("notes").paginate(paginationOpts);
    return {
      ...page,
      page: page.page.map(({ key, body, team }) => ({
        key,
        body,
        ...(team === undefined ? {} : { team }),
      })),
    };
  },
});
