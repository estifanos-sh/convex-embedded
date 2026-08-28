import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./embedded";

export * from "../../../../../convex/documents";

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
