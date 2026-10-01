import { v } from "convex/values";

import { mutation } from "./_generated/server";
import { read as readTime } from "./time";

/**
 * Deliberately hosted so rollback can be verified against an invalid replay target. A hosted
 * function cannot see `title` or `body` at all — the hosted data model omits merge fields — so this
 * inserts only the plain columns.
 */
export const rawMutationTarget = mutation({
  args: { slug: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.db.insert("documents", {
      slug: args.slug,
      updatedAt: readTime(),
    });
    return null;
  },
});
