import { v } from "convex/values";

import { remote } from "./embedded";

export const hostedUrl = remote.query({
  args: { token: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, args) => {
    const attachment = await ctx.db
      .query("attachments")
      .withIndex("by_token", (q) => q.eq("token", args.token))
      .unique();
    return attachment ? await ctx.storage.getUrl(attachment.storageId) : null;
  },
});

export const serve = remote.internalQuery({
  args: { token: v.string() },
  returns: v.union(
    v.object({
      contentType: v.string(),
      storageId: v.id("_storage"),
    }),
    v.null(),
  ),
  handler: async (ctx, args) => {
    const attachment = await ctx.db
      .query("attachments")
      .withIndex("by_token", (q) => q.eq("token", args.token))
      .unique();
    return attachment
      ? { contentType: attachment.contentType, storageId: attachment.storageId }
      : null;
  },
});
