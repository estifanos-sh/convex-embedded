import { v } from "convex/values";
import { replicated } from "./embeddedTransport/files.replicated";
import { attachmentUrl } from "./lib/attachments";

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
  handler: async (ctx, args) => {
    if (!(await ctx.db.get(args.documentId))) throw new Error("Document not found.");
    if (!Number.isSafeInteger(args.size) || args.size < 0 || args.size > 8 * 1024 * 1024) {
      throw new Error("Attachments must be 8 MB or smaller.");
    }
    const file = await ctx.db.system.get(args.storageId);
    if (!file) throw new Error("The uploaded file is unavailable.");
    if (file.size !== args.size) throw new Error("The uploaded file size does not match.");
    if (file.contentType !== undefined && file.contentType !== args.contentType) {
      throw new Error("The uploaded file type does not match.");
    }
    const existing = await ctx.db
      .query("attachments")
      .withIndex("by_token", (q) => q.eq("token", args.token))
      .unique();
    if (existing) {
      if (
        existing.documentId === args.documentId &&
        existing.storageId === args.storageId &&
        existing.name === args.name &&
        existing.size === args.size &&
        existing.contentType === args.contentType
      ) {
        return existing.token;
      }
      throw new Error("Attachment token is already in use.");
    }
    const storageAttachment = await ctx.db
      .query("attachments")
      .withIndex("by_storageId", (q) => q.eq("storageId", args.storageId))
      .unique();
    if (storageAttachment) throw new Error("The file is already attached.");
    await ctx.db.insert("attachments", args);
    return args.token;
  },
});

export const resolve = replicated.query({
  args: { token: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, args) => await attachmentUrl(ctx.db, ctx.storage, args.token),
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

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module; the module keeps no state.
export const experimental_reuseContext = true;
