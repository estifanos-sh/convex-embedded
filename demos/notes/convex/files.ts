import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/files";
import { member } from "./lib/access";
import { fileRow } from "./lib/rows";
import { sealedFile } from "./schema";
import { attach as attachFile, attachmentByToken, attachmentUrl } from "./lib/attachments";

export const experimental_reuseContext = true;

export const generateUploadUrl = replicated.mutation({
  args: {},
  returns: v.string(),
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});

/** Attaches an uploaded file to a page under `token`, which its block's `url` names. */
export const attach = replicated.mutation({
  args: { space: v.id("spaces"), page: v.id("pages"), token: v.string(), file: sealedFile },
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

/** A page's files, a page at a time, each with what `_storage` holds of it and its URL. */
export const list = replicated.query({
  args: { page: v.id("pages"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(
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
  handler: async (ctx, { page, paginationOpts }) => {
    const row = await ctx.db.get(page);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: page });
    await member(ctx, row.space, "viewer");
    const files = await ctx.db
      .query("files")
      .withIndex("by_page", (q) => q.eq("page", page))
      .paginate(paginationOpts);
    const listed = [];
    for (const file of files.page)
      listed.push({
        file,
        stored: await ctx.db.system.get("_storage", file.file),
        url: await ctx.storage.getUrl(file.file),
      });
    return { ...files, page: listed };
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
    await ctx.storage.delete(file.file);
    await ctx.db.delete(id);
    return null;
  },
});
