import { v } from "convex/values";

import { replicated } from "./embeddedTransport/cards.replicated";

/** Card `n`, holding `note` when one is given. */
export const seed = replicated.mutation({
  args: { n: v.number(), note: v.optional(v.string()) },
  handler: async (ctx, { n, note }) => {
    await ctx.db.insert("cards", note === undefined ? { n } : { n, note });
    return null;
  },
});

/** The first `limit` cards by `n`, each with its note: a first read of one builds it in all. */
export const page = replicated.query({
  args: { limit: v.number() },
  handler: async (ctx, { limit }) =>
    (await ctx.db.query("cards").withIndex("by_n").take(limit)).map(({ n, note }) => ({
      n,
      note: note ?? null,
    })),
});
