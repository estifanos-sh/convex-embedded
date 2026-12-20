import { getAuthUserId } from "@convex-dev/auth/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/vaults";

/** Removes `user` from `vault`, which only a member may. */
export const remove = replicated.mutation({
  args: { vault: v.id("vaults"), user: v.string() },
  handler: async (ctx, { vault, user }) => {
    const caller = await getAuthUserId(ctx);
    const rows = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault))
      .collect();
    if (!rows.some((row) => row.user === caller)) throw new ConvexError({ code: "NOT_A_MEMBER" });
    for (const row of rows) if (row.user === user) await ctx.db.delete(row._id);
  },
});
