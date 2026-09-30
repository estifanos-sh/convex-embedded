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
 * `updatedAt`, so two concurrent `write` edits conflict on that plain field instead of merging. It
 * splices the title it read and patches it back; the engine diffs the write into the group.
 */
export const retitle = replicated.mutation({
  merge: { documents: ["title"] },
  args: { id: v.id("documents"), index: v.number(), delete: v.number(), insert: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    if (document === null) throw new Error("retitle: document not found");
    const scalars = Array.from(document.title);
    if (args.index + args.delete > scalars.length)
      throw new Error(`retitle: nothing renders at ${args.index + args.delete - 1}`);
    scalars.splice(args.index, args.delete, ...Array.from(args.insert));
    await ctx.db.patch(args.id, { title: scalars.join("") });
    return null;
  },
});
