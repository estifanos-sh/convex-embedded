import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local.js";

/** Records that this device opened `page` at `at`, its one entry in Recent. */
export const visit = local.mutation({
  args: { page: v.id("pages"), at: v.number() },
  returns: v.null(),
  handler: async (ctx, { page, at }) => {
    const seen = await ctx.db
      .query("recent")
      .withIndex("by_page", (q) => q.eq("page", page))
      .unique();
    if (seen === null) await ctx.db.insert("recent", { page, at });
    else await ctx.db.patch(seen._id, { at });
    return null;
  },
});

/** The pages this device opened, most recent first, a page at a time, those still standing. */
export const list = local.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const visits = await ctx.db
      .query("recent")
      .withIndex("by_at")
      .order("desc")
      .paginate(paginationOpts);
    const pages = [];
    for (const visit of visits.page) {
      const page = await ctx.db.get(visit.page);
      if (page === null || page.trashedAt !== undefined) continue;
      if ((await ctx.db.get(page.space)) !== null) pages.push({ page, at: visit.at });
    }
    return { ...visits, page: pages };
  },
});
