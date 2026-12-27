import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/signin";

/** The `signin` check's sign-in (`bench/signin.ts`): a caller's row, whose id its token names. */
export const enroll = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await ctx.db.insert("watch", { run, n: 0, body: "caller" }),
});

/** Who calls, and the row their token's subject names. */
export const read = replicated.query({
  args: {},
  handler: async (ctx) => {
    const identity = await ctx.auth.getUserIdentity();
    if (identity === null) return null;
    const id = ctx.db.normalizeId("watch", identity.subject);
    return { subject: identity.subject, row: id === null ? null : await ctx.db.get(id) };
  },
});

/** The caller's row, refused as an application refuses a caller it cannot find. */
export const require = replicated.query({
  args: {},
  handler: async (ctx) => {
    const identity = await ctx.auth.getUserIdentity();
    const id = identity === null ? null : ctx.db.normalizeId("watch", identity.subject);
    const row = id === null ? null : await ctx.db.get(id);
    if (row === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    return row;
  },
});

export const experimental_reuseContext = true;
