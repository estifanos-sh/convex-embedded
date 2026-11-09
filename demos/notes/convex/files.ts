import { v } from "convex/values";
import { replicated } from "./_embedded/files";
import { attach as attachFile, attachmentUrl } from "./lib/attachments";

export const generateUploadUrl = replicated.mutation({
  args: {},
  returns: v.string(),
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});

export const attach = replicated.mutation({
  args: {
    contentType: v.string(),
    documentId: v.id("documents"),
    name: v.string(),
    size: v.number(),
    storageId: v.id("_storage"),
    token: v.string(),
  },
  returns: v.string(),
  handler: async (ctx, args) => await attachFile(ctx, args),
});

export const resolve = replicated.query({
  args: { token: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, args) => await attachmentUrl(ctx.db, ctx.storage, args.token),
});

export const list = replicated.query({
  args: { documentId: v.id("documents") },
  returns: v.any(),
  handler: async (ctx, args) => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.documentId))
      .collect();
    return await Promise.all(
      rows.map(async (row) => ({
        ...row,
        file: await ctx.db.system.get("_storage", row.storageId),
        url: await ctx.storage.getUrl(row.storageId),
      })),
    );
  },
});

/** Deletes a stored file; the attachment rows naming it stay, as Convex keeps them. */
export const remove = replicated.mutation({
  args: { storageId: v.id("_storage") },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.storage.delete(args.storageId);
    return null;
  },
});

/** One stored file as a function reads it: its `_storage` document and its URL. */
export const read = replicated.query({
  args: { storageId: v.id("_storage") },
  returns: v.any(),
  handler: async (ctx, args) => ({
    file: await ctx.db.system.get("_storage", args.storageId),
    url: await ctx.storage.getUrl(args.storageId),
  }),
});
