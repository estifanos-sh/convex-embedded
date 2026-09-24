import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./embedded";

export * from "../../../../../demos/app/convex/documents";

export const page = replicated.query({
  args: {
    paginationOpts: paginationOptsValidator,
    prefix: v.string(),
  },
  returns: v.any(),
  handler: async (ctx, args) => {
    return await ctx.db
      .query("documents")
      .withIndex("by_slug", (q) => q.gte("slug", args.prefix).lt("slug", `${args.prefix}\uffff`))
      .paginate(args.paginationOpts);
  },
});

/**
 * A title edit that writes only the collaborative title: the app's `write` also stamps the plain
 * `updatedAt`, so two concurrent `write` edits conflict on that plain field instead of merging.
 */
export const retitle = replicated.mutation({
  merge: { documents: ["title"] },
  args: {
    id: v.id("documents"),
    splices: v.array(v.object({ index: v.number(), delete: v.number(), insert: v.string() })),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    for (const splice of args.splices) {
      await ctx.db.text.splice("documents", args.id, "title", splice);
    }
    return null;
  },
});
