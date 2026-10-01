import { v } from "convex/values";

import { internalQuery, query } from "./_generated/server";
import { attachmentByToken, attachmentUrl } from "./lib/attachments";

export const hostedUrl = query({
  args: { token: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, args) => await attachmentUrl(ctx.db, ctx.storage, args.token),
});

export const serve = internalQuery({
  args: { token: v.string() },
  returns: v.union(
    v.object({
      contentType: v.string(),
      storageId: v.id("_storage"),
    }),
    v.null(),
  ),
  handler: async (ctx, args) => {
    const attachment = await attachmentByToken(ctx.db, args.token);
    return attachment
      ? { contentType: attachment.contentType, storageId: attachment.storageId }
      : null;
  },
});
