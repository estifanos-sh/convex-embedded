import { v } from "convex/values";

import { replicated } from "./_embedded/people";
import { caller } from "./lib/access";
import { personRow } from "./lib/rows";

export const experimental_reuseContext = true;

/** The `people` row of `user`, named `name`, the username they signed up with (`auth.ts`). */
export const name = replicated.internalMutation({
  args: { user: v.id("users"), name: v.string() },
  returns: v.null(),
  handler: async (ctx, { user, name }) => {
    const held = await ctx.db
      .query("people")
      .withIndex("by_user", (q) => q.eq("user", user))
      .unique();
    if (held === null) await ctx.db.insert("people", { user, name });
    return null;
  },
});

/**
 * The caller's `people` row, `null` until the deployment named it: the read that puts it on the
 * device, so every handler naming the caller runs there offline.
 */
export const me = replicated.query({
  args: {},
  returns: v.union(personRow, v.null()),
  handler: async (ctx) => {
    const { user } = await caller(ctx);
    return await ctx.db
      .query("people")
      .withIndex("by_user", (q) => q.eq("user", user))
      .unique();
  },
});
