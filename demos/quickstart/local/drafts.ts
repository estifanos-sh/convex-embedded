import { v } from "convex/values";

import { local } from "../convex/embedded.generated";

export const save = local.mutation({
  args: { noteId: v.id("notes"), text: v.string() },
  handler: async (ctx, { noteId, text }) => {
    const draft = await ctx.db
      .query("drafts")
      .withIndex("by_noteId", (q) => q.eq("noteId", noteId))
      .unique();
    if (draft === null) await ctx.db.insert("drafts", { noteId, text });
    else await ctx.db.patch(draft._id, { text });
  },
});

export const get = local.query({
  args: { noteId: v.id("notes") },
  handler: async (ctx, { noteId }) =>
    await ctx.db
      .query("drafts")
      .withIndex("by_noteId", (q) => q.eq("noteId", noteId))
      .unique(),
});
