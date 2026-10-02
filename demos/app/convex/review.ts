import { ConvexError, v } from "convex/values";

import { replicated } from "./embedded";

const statusValidator = v.union(v.literal("draft"), v.literal("review"), v.literal("published"));

/** A document's review status, and who set it. */
export const get = replicated.query({
  args: { id: v.id("documents") },
  returns: v.union(
    v.null(),
    v.object({ status: statusValidator, reviewer: v.union(v.string(), v.null()) }),
  ),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    if (document === null) return null;
    return { status: document.status ?? "draft", reviewer: document.reviewer ?? null };
  },
});

/**
 * Moves a document to `status` as the signed-in reviewer. A published document is final: a
 * device that changed its status offline, unaware another had published it, is refused when the
 * deployment replays the change, and keeps its write as a `rejected` revision. A device that
 * changed it from a status another device has since changed conflicts, and keeps its write as a
 * `conflict` revision.
 */
export const update = replicated.mutation({
  args: { id: v.id("documents"), status: statusValidator },
  returns: v.null(),
  handler: async (ctx, args) => {
    const identity = await ctx.auth.getUserIdentity();
    if (identity === null) throw new ConvexError({ code: "UNAUTHENTICATED" });
    const document = await ctx.db.get(args.id);
    if (document === null) throw new ConvexError({ code: "NOT_FOUND" });
    if (document.status === "published") throw new ConvexError({ code: "PUBLISHED" });
    await ctx.db.patch(args.id, {
      status: args.status,
      reviewer: identity.name ?? identity.subject,
    });
    return null;
  },
});
