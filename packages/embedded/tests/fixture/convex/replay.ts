import { ConvexError, v } from "convex/values";

import { replicated } from "./embedded";

/**
 * Moves plain columns on two rows in one mutation. `slug` rather than `title` carries the string
 * edit: `title` is a merge field, and the settlement compares after-images by their plain hash, so a
 * title-only move would leave both after-images equal to the server's and retain no revision.
 */
export const updatePair = replicated.mutation({
  args: {
    first: v.id("documents"),
    second: v.id("documents"),
    firstSlug: v.string(),
    secondSlug: v.string(),
    updatedAt: v.number(),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    const first = await ctx.db.get(args.first);
    const second = await ctx.db.get(args.second);
    if (!first || !second) throw new Error("Document not found.");
    await ctx.db.patch(args.first, { slug: `${args.firstSlug}-intermediate` });
    await ctx.db.patch(args.first, { slug: args.firstSlug, updatedAt: args.updatedAt });
    await ctx.db.patch(args.second, { slug: args.secondSlug, updatedAt: args.updatedAt });
    return null;
  },
});

/**
 * Inserts a document whose collaborative fields start empty. An empty field needs no seed group, so
 * a hand-built replay envelope carries no merge initializer; a non-empty one would need a seed an
 * Embedded client authors.
 */
export const insertNull = replicated.mutation({
  args: { slug: v.string(), updatedAt: v.number() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.db.insert("documents", {
      body: {},
      slug: args.slug,
      title: "",
      updatedAt: args.updatedAt,
    });
    return null;
  },
});

/**
 * Renames a document and inserts `text` at the start of its title, unless the deployment has
 * locked it: a locked slug makes the handler refuse the replay, so the write is `rejected` and
 * stays on its device alone.
 */
export const guarded = replicated.mutation({
  args: { id: v.id("documents"), slug: v.string(), text: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    if (!document) throw new Error("Document not found.");
    if (document.slug.startsWith("locked")) throw new ConvexError("locked");
    await ctx.db.patch(args.id, { slug: args.slug });
    if (args.text !== "") await ctx.db.patch(args.id, { title: args.text + document.title });
    return null;
  },
});

/** Counts a document's `updatedAt` up by one from whatever the run reads. */
export const bump = replicated.mutation({
  args: { id: v.id("documents") },
  returns: v.null(),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    if (!document) throw new Error("Document not found.");
    await ctx.db.patch(args.id, { updatedAt: document.updatedAt + 1 });
    return null;
  },
});

/** Stamps `updatedAt` on every document whose slug starts with `prefix` that the run reads. */
export const stamp = replicated.mutation({
  args: { prefix: v.string(), updatedAt: v.number() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const rows = await ctx.db
      .query("documents")
      .withIndex("by_slug", (q) => q.gte("slug", args.prefix).lt("slug", `${args.prefix}￿`))
      .take(64);
    for (const row of rows) await ctx.db.patch(row._id, { updatedAt: args.updatedAt });
    return null;
  },
});
