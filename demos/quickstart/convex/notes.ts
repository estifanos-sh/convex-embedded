import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./embedded";

export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) =>
    await ctx.db.query("notes").withIndex("by_updatedAt").order("desc").paginate(paginationOpts),
});

export const get = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

export const search = replicated.query({
  args: { text: v.string() },
  handler: async (ctx, { text }) =>
    await ctx.db
      .query("notes")
      .withSearchIndex("search_body", (q) => q.search("body", text))
      .take(10),
});

export const create = replicated.mutation({
  args: { title: v.string() },
  handler: async (ctx, { title }) =>
    await ctx.db.insert("notes", {
      title,
      body: "",
      likes: 0,
      tags: [],
      updatedAt: Date.now(),
    }),
});

export const write = replicated.mutation({
  args: { id: v.id("notes"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body, updatedAt: Date.now() });
  },
});

export const like = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error("Note not found.");
    await ctx.db.patch(id, { likes: note.likes + 1 });
  },
});

export const tag = replicated.mutation({
  args: { id: v.id("notes"), tag: v.string() },
  handler: async (ctx, { id, tag }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error("Note not found.");
    await ctx.db.patch(id, { tags: [...note.tags, tag] });
  },
});
