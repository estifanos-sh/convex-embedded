import { v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { replicated } from "./_embedded/cards";

/** Card `n`, holding `note` when one is given; answers its id. */
export const seed = replicated.mutation({
  args: { n: v.number(), note: v.optional(v.string()) },
  handler: async (ctx, { n, note }) =>
    await ctx.db.insert("cards", note === undefined ? { n } : { n, note }),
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

/** Card `n`'s note, `null` when it has none. */
export const one = replicated.query({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    return card === null ? null : { ...card, note: card.note ?? null };
  },
});

/** Card `n`'s note set to `note`, which its argument declares the note's whole value. */
export const note = replicated.mutation({
  args: { n: v.number(), note: e.text() },
  handler: async (ctx, { n, note }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    if (card !== null) await ctx.db.patch(card._id, { note });
    return null;
  },
});

/** Card `n`'s plain tag set to `tag`. */
export const tag = replicated.mutation({
  args: { n: v.number(), tag: v.string() },
  handler: async (ctx, { n, tag }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    if (card !== null) await ctx.db.patch(card._id, { tag });
    return null;
  },
});

/** Card `n`'s note set to `note`, its declared whole value, followed by its tag. */
export const tagged = replicated.mutation({
  args: { n: v.number(), note: e.text() },
  handler: async (ctx, { n, note }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    if (card !== null) await ctx.db.patch(card._id, { note: `${note}${card.tag ?? ""}` });
    return null;
  },
});
