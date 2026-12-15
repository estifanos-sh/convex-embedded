import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local.js";

/** Pins or unpins a page on this device; answers whether it is pinned now. */
export const toggle = local.mutation({
  args: { page: v.id("pages") },
  returns: v.boolean(),
  handler: async (ctx, { page }) => {
    const pin = await ctx.db
      .query("pins")
      .withIndex("by_page", (q) => q.eq("page", page))
      .unique();
    if (pin) {
      await ctx.db.delete(pin._id);
      return false;
    }
    await ctx.db.insert("pins", { page });
    return true;
  },
});

/** Whether this device pinned `page`. */
export const holds = local.query({
  args: { page: v.id("pages") },
  returns: v.boolean(),
  handler: async (ctx, { page }) =>
    (await ctx.db
      .query("pins")
      .withIndex("by_page", (q) => q.eq("page", page))
      .unique()) !== null,
});

/** This device's pinned pages that still stand, a page at a time. */
export const pinned = local.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const pins = await ctx.db.query("pins").paginate(paginationOpts);
    const pages = [];
    for (const pin of pins.page) {
      const page = await ctx.db.get(pin.page);
      if (page === null || page.trashedAt !== undefined) continue;
      if ((await ctx.db.get(page.space)) !== null) pages.push(page);
    }
    return { ...pins, page: pages };
  },
});
