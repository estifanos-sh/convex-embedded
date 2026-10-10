import { v } from "convex/values";

import { mutation, query } from "./server";

const entryValidator = v.object({ table: v.string(), number: v.number() });

/** Every app table number the deployment has found (`server/numbers.ts`). */
export const read = query({
  args: {},
  returns: v.array(entryValidator),
  handler: async (ctx) =>
    (await ctx.db.query("tableNumbers").collect()).map(({ table, number }) => ({ table, number })),
});

/** Keeps each found number, replacing the one a table kept before it was recreated. */
export const write = mutation({
  args: { entries: v.array(entryValidator) },
  returns: v.null(),
  handler: async (ctx, { entries }) => {
    for (const { table, number } of entries) {
      const held = await ctx.db
        .query("tableNumbers")
        .withIndex("by_table", (q) => q.eq("table", table))
        .unique();
      if (held === null) await ctx.db.insert("tableNumbers", { table, number });
      else if (held.number !== number) await ctx.db.patch(held._id, { number });
    }
    return null;
  },
});
