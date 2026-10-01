import { ConvexError, v } from "convex/values";

import { replicated } from "./embedded";

/** A slug ending in `LOCK` marks a row the deployment refuses `set` on. */
const LOCK = "~";

/**
 * The client state machine's plain write: `updatedAt` set to `value`. It reads the row's slug, so
 * a replay witnesses `slug` and `updatedAt`, and the handler refuses a missing or locked row.
 */
export const set = replicated.mutation({
  args: { id: v.id("documents"), value: v.number() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const row = await ctx.db.get(args.id);
    if (row === null) throw new ConvexError("missing");
    if (row.slug.endsWith(LOCK)) throw new ConvexError("locked");
    await ctx.db.patch(args.id, { updatedAt: args.value });
    return null;
  },
});

/** Locks the row, or unlocks a locked one, by its slug. */
export const lock = replicated.mutation({
  args: { id: v.id("documents") },
  returns: v.null(),
  handler: async (ctx, args) => {
    const row = await ctx.db.get(args.id);
    if (row === null) throw new ConvexError("missing");
    const slug = row.slug.endsWith(LOCK) ? row.slug.slice(0, -LOCK.length) : `${row.slug}${LOCK}`;
    await ctx.db.patch(args.id, { slug });
    return null;
  },
});
