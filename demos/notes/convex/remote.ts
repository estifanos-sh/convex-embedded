import { v } from "convex/values";

import { internalQuery, query } from "./_generated/server";
import { attachmentByToken, attachmentUrl } from "./lib/attachments";

export const hostedUrl = query({
  args: { token: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, args) => await attachmentUrl(ctx.db, ctx.storage, args.token),
});

/**
 * A shared page's file by its token, for the HTTP route; a private page's file is ciphertext the
 * deployment cannot serve, so its token answers nothing here.
 */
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
    if (attachment === null || (await ctx.db.get(attachment.space))?.kind !== "shared") return null;
    const stored = await ctx.db.system.get(attachment.file);
    return stored === null
      ? null
      : {
          contentType: stored.contentType ?? "application/octet-stream",
          storageId: attachment.file,
        };
  },
});
