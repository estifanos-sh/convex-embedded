import { v } from "convex/values";

import { local } from "../convex/embedded.generated";

/** Late note `n`'s note as the device holds it, `null` when it has none. */
export const one = local.query({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    const late = await ctx.db
      .query("lates")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    return late === null ? null : { note: late.note ?? null };
  },
});
