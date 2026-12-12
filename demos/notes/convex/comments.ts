import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { e } from "@estifanos-sh/convex-embedded/values";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/comments";
import { caller, kind, member } from "./lib/access";
import { commentRow } from "./lib/rows";
import { sealedComment } from "./schema";

/** A page's comments, oldest first, a page at a time. */
export const list = replicated.query({
  args: { page: v.id("pages"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(commentRow),
  handler: async (ctx, { page, paginationOpts }) => {
    const row = await ctx.db.get(page);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: page });
    await member(ctx, row.space, "viewer");
    return await ctx.db
      .query("comments")
      .withIndex("by_page", (q) => q.eq("page", page))
      .paginate(paginationOpts);
  },
});

/**
 * A comment on a page, or on one of its blocks, by the caller, which any member may write, a
 * viewer included. A shared space's comment is `body`, a private one's `sealed`.
 */
export const create = replicated.mutation({
  args: {
    space: v.id("spaces"),
    page: v.id("pages"),
    block: v.optional(v.id("blocks")),
    body: v.string(),
    sealed: v.optional(sealedComment),
  },
  returns: v.id("comments"),
  handler: async (ctx, { space, page, block, body, sealed }) => {
    await member(ctx, space, "viewer");
    const { user, name } = await caller(ctx);
    const row = await ctx.db.get(page);
    if (row === null || row.space !== space) throw new ConvexError({ code: "NOT_FOUND", id: page });
    const kind = (await ctx.db.get(space))?.kind;
    if (kind === "private" ? body !== "" : sealed !== undefined)
      throw new ConvexError({ code: "SEALED", field: "body" });
    return await ctx.db.insert("comments", {
      space,
      page,
      ...(block === undefined ? {} : { block }),
      author: user,
      name,
      body,
      ...(sealed === undefined ? {} : { sealed }),
      reactions: 0,
    });
  },
});

/** A shared comment's text as its author's editor shows it, merged with concurrent edits. */
export const edit = replicated.mutation({
  args: { id: v.id("comments"), body: e.text() },
  returns: v.null(),
  handler: async (ctx, { id, body }) => {
    const comment = await ctx.db.get(id);
    if (comment === null) throw new ConvexError({ code: "NOT_FOUND", id });
    const { user } = await caller(ctx);
    if (comment.author !== user) throw new ConvexError({ code: "FORBIDDEN", id });
    if ((await kind(ctx, comment.space)) === "private")
      throw new ConvexError({ code: "SEALED", field: "body" });
    await ctx.db.patch(id, { body });
    return null;
  },
});

/** A private comment's text, sealed, which only its author rewrites. */
export const seal = replicated.mutation({
  args: { space: v.id("spaces"), id: v.id("comments"), sealed: sealedComment },
  returns: v.null(),
  handler: async (ctx, { space, id, sealed }) => {
    const comment = await ctx.db.get(id);
    if (comment === null || comment.space !== space)
      throw new ConvexError({ code: "NOT_FOUND", id });
    const { user } = await caller(ctx);
    if (comment.author !== user) throw new ConvexError({ code: "FORBIDDEN", id });
    await ctx.db.patch(id, { sealed });
    return null;
  },
});

/**
 * Adds `delta` to a comment's reactions. The count is written as a plain value; the engine authors
 * the difference, so reactions from every device add up rather than overwrite.
 */
export const react = replicated.mutation({
  args: { id: v.id("comments"), delta: v.union(v.literal(1), v.literal(-1)) },
  returns: v.null(),
  handler: async (ctx, { id, delta }) => {
    const comment = await ctx.db.get(id);
    if (comment === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, comment.space, "viewer");
    await ctx.db.patch(id, { reactions: comment.reactions + delta });
    return null;
  },
});

/** Deletes a comment, which its author or an owner of its space may. */
export const remove = replicated.mutation({
  args: { id: v.id("comments") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const comment = await ctx.db.get(id);
    if (comment === null) return null;
    const { user } = await caller(ctx);
    await member(ctx, comment.space, comment.author === user ? "viewer" : "owner");
    await ctx.db.delete(id);
    return null;
  },
});
