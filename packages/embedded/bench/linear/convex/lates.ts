import { v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { replicated } from "./_embedded/lates";

/** Late note `n`, with no note; answers its id. */
export const seed = replicated.mutation({
  args: { n: v.number() },
  handler: async (ctx, { n }) => await ctx.db.insert("lates", { n }),
});

/** Late note `n` without its note, which its page discloses lazily. */
export const held = replicated.query({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    const late = await ctx.db
      .query("lates")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    return late;
  },
});

/** Late note `n`'s note, `null` when it has none. */
export const one = replicated.query({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    const late = await ctx.db
      .query("lates")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    return late === null ? null : { note: late.note ?? null };
  },
});

/** Late note `n`'s note set to `note`, which its argument declares the note's whole value. */
export const set = replicated.mutation({
  args: { n: v.number(), note: e.text() },
  handler: async (ctx, { n, note }) => {
    const late = await ctx.db
      .query("lates")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    if (late !== null) await ctx.db.patch(late._id, { note });
    return null;
  },
});

export const experimental_reuseContext = true;
