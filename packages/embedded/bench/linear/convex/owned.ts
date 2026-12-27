import { getAuthUserId } from "@convex-dev/auth/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/owned";

/** The `principal` check's `count` rows of `run`, its caller's. */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const owner = await getAuthUserId(ctx);
    if (owner === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    for (let n = 0; n < count; n += 1) await ctx.db.insert("owned", { owner, run, n });
  },
});

/** The `principal` check's row `n` of `run`, its owner the caller's Convex Auth user. */
export const add = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const owner = await getAuthUserId(ctx);
    if (owner === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    return await ctx.db.insert("owned", { owner, run, n });
  },
});

/** The caller's rows of `run` in `n` order, none signed out. */
export const mine = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const owner = await getAuthUserId(ctx);
    if (owner === null) return null;
    return await ctx.db
      .query("owned")
      .withIndex("by_owner", (q) => q.eq("owner", owner).eq("run", run))
      .collect();
  },
});

/** Who `getAuthUserId` answers the caller is, and the session its token names. */
export const whoami = replicated.query({
  args: {},
  handler: async (ctx) => ({
    user: await getAuthUserId(ctx),
    session: (await ctx.auth.getUserIdentity())?.subject ?? null,
  }),
});

export const experimental_reuseContext = true;
