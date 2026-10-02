import { v } from "convex/values";

import { replicated } from "./embedded";

export const generateUploadUrl = replicated.mutation({
  args: {},
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});

export const attach = replicated.mutation({
  args: { id: v.id("notes"), photo: v.id("_storage") },
  handler: async (ctx, { id, photo }) => {
    await ctx.db.patch(id, { photo });
  },
});

export const photo = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    return note?.photo === undefined ? null : await ctx.storage.getUrl(note.photo);
  },
});
