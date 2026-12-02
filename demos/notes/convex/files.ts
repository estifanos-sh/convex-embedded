import { v } from "convex/values";

import { replicated } from "./_embedded/files";
import { member } from "./lib/access";
import { fileRow } from "./lib/rows";
import { attach as attachFile, attachmentByToken, attachmentUrl } from "./lib/attachments";

export const generateUploadUrl = replicated.mutation({
  args: {},
  returns: v.string(),
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});

/** Attaches an uploaded file to a shared page under `token`, which its block's `url` names. */
export const attach = replicated.mutation({
  args: {
    contentType: v.string(),
    space: v.id("spaces"),
    page: v.id("pages"),
    name: v.string(),
    size: v.number(),
    storageId: v.id("_storage"),
    token: v.string(),
  },
  returns: v.string(),
  handler: async (ctx, args) => await attachFile(ctx, args),
});

/**
 * Where the file under `token` reads: on a private page's member device, its bytes opened under
 * the file's own type.
 */
export const resolve = replicated.query({
  args: { token: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, { token }) => {
    const attachment = await attachmentByToken(ctx.db, token);
    if (attachment === null) return null;
    await member(ctx, attachment.space, "viewer");
    return await attachmentUrl(ctx.db, ctx.storage, token);
  },
});

/** A page's files, whole, each with what `_storage` holds of it and its URL. */
export const list = replicated.query({
  args: { page: v.id("pages") },
  returns: v.array(
    v.object({
      file: fileRow,
      stored: v.union(
        v.object({
          _id: v.id("_storage"),
          _creationTime: v.number(),
          contentType: v.optional(v.string()),
          sha256: v.string(),
          size: v.number(),
        }),
        v.null(),
      ),
      url: v.union(v.string(), v.null()),
    }),
  ),
  handler: async (ctx, { page }) => {
    const row = await ctx.db.get(page);
    if (row === null) return [];
    await member(ctx, row.space, "viewer");
    const files = [];
    for await (const file of ctx.db
      .query("files")
      .withIndex("by_page", (q) => q.eq("page", page))) {
      const stored = file.file ?? file.sealed;
      files.push({
        file,
        stored: stored === undefined ? null : await ctx.db.system.get("_storage", stored),
        url: stored === undefined ? null : await ctx.storage.getUrl(stored),
      });
    }
    return files;
  },
});

/** Deletes a page's file and its row; a block naming it shows it gone. */
export const remove = replicated.mutation({
  args: { id: v.id("files") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const file = await ctx.db.get(id);
    if (file === null) return null;
    await member(ctx, file.space, "editor");
    const stored = file.file ?? file.sealed;
    if (stored !== undefined) await ctx.storage.delete(stored);
    await ctx.db.delete(id);
    return null;
  },
});
