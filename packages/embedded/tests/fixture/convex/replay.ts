import { v } from "convex/values";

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
 * Inserts only plain columns. A collaborative field's initial state is a seed group an Embedded
 * client authors, which a hand-built replay envelope cannot carry; the replay and settlement laws
 * these tests pin do not depend on it.
 */
export const insertNull = replicated.mutation({
  args: { slug: v.string(), updatedAt: v.number() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.db.insert("documents", { slug: args.slug, updatedAt: args.updatedAt });
    return null;
  },
});
