import { v } from "convex/values";

import { replicated } from "./embedded";

export const generateUploadUrl = replicated.mutation({
  args: {},
  returns: v.string(),
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});

/** Names a stored file from an attachment row of `documentId`. */
export const attach = replicated.mutation({
  args: { documentId: v.id("documents"), storageId: v.id("_storage"), name: v.string() },
  returns: v.id("attachments"),
  handler: async (ctx, args) => {
    const file = await ctx.db.system.get("_storage", args.storageId);
    if (file === null) throw new Error("The file is unavailable.");
    return await ctx.db.insert("attachments", {
      contentType: file.contentType ?? "application/octet-stream",
      documentId: args.documentId,
      name: args.name,
      size: file.size,
      storageId: args.storageId,
      token: args.name,
    });
  },
});

/** Every attachment of `documentId` with its file's metadata and URL, as a page renders them. */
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
        id: row._id,
        name: row.name,
        storageId: row.storageId,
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
