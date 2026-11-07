import { v } from "convex/values";

import { replicated } from "./_embedded/meta";

/** The longest tag a document takes. */
const TAG_LENGTH = 32;

/**
 * A document's row of likes and tags, whole so a device holds it, or `null` until the device holds
 * the row a document is created with. A device writes them only once it holds that row: one that
 * wrote a row of its own meanwhile would insert a row the deployment's run of the same mutation
 * does not.
 */
export const get = replicated.query({
  args: { id: v.id("documents") },
  returns: v.union(
    v.null(),
    v.object({
      _creationTime: v.number(),
      _id: v.id("meta"),
      documentId: v.id("documents"),
      likes: v.number(),
      tags: v.array(v.string()),
    }),
  ),
  handler: async (ctx, args) =>
    await ctx.db
      .query("meta")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
      .first(),
});

/**
 * Adds `delta` to a document's likes. The count is written as a plain value; the engine authors
 * the difference, so likes from every device add up rather than overwrite.
 */
export const updateLikes = replicated.mutation({
  args: { id: v.id("documents"), delta: v.union(v.literal(1), v.literal(-1)) },
  returns: v.null(),
  handler: async (ctx, args) => {
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
      .first();
    if (meta === null) throw new Error("Document not found.");
    await ctx.db.patch(meta._id, { likes: meta.likes + args.delta });
    return null;
  },
});

/**
 * Adds or removes one tag. The set is written as a plain value; the engine authors the membership
 * change, so tags added on different devices are all kept.
 */
export const updateTags = replicated.mutation({
  args: { id: v.id("documents"), tag: v.string(), present: v.boolean() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const tag = args.tag.trim().toLowerCase();
    if (tag.length === 0 || tag.length > TAG_LENGTH) {
      throw new Error(`A tag holds 1 to ${TAG_LENGTH} characters.`);
    }
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
      .first();
    if (meta === null) throw new Error("Document not found.");
    const tags = meta.tags.filter((held) => held !== tag);
    await ctx.db.patch(meta._id, { tags: args.present ? [...tags, tag] : tags });
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module; the module keeps no state.
export const experimental_reuseContext = true;
