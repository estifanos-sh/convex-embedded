import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated, revisions } from "./embedded";

const history = revisions("notes");

// Every note is shared in the quickstart, so a caller may reach the revisions of any note that
// exists. An application with owners checks them where each handler checks this.

export const restore = replicated.mutation({
  args: { id: v.id("notes"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Note not found.");
    return await history.restore(ctx, id, revId);
  },
});

export const create = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Note not found.");
    return await history.create(ctx, id);
  },
});

export const get = replicated.query({
  args: { id: v.id("notes"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Note not found.");
    return await history.get(ctx, id, revId);
  },
});

export const list = replicated.query({
  args: { id: v.id("notes"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { id, paginationOpts }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Note not found.");
    return await history.list(ctx, id, paginationOpts);
  },
});

export const remove = replicated.mutation({
  args: { id: v.id("notes"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Note not found.");
    return await history.remove(ctx, id, revId);
  },
});
