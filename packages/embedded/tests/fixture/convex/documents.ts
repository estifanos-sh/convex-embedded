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
 * splices as an application does: it locates the scalars it retracts and the one it inserts after.
 */
export const retitle = replicated.mutation({
  merge: { documents: ["title"] },
  args: { id: v.id("documents"), index: v.number(), delete: v.number(), insert: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const title = ctx.db.field("documents", args.id, "title");
    const scalars = [];
    for (let at = args.index; at < args.index + args.delete; at += 1) {
      const located = await title.locate({ index: at });
      if (located === null) throw new Error(`retitle: nothing renders at ${at}`);
      const { operationId, scalarOffset } = located.id;
      scalars.push({ operationId, scalarOffset, count: 1 });
    }
    if (scalars.length > 0) await title.retract({ scalars });
    if (args.insert === "") return null;
    const before = args.index === 0 ? null : await title.locate({ index: args.index - 1 });
    await title.insert({
      at: before === null ? { type: "start" } : { type: "after", anchor: before.id },
      text: args.insert,
    });
    return null;
  },
});

/**
 * One key of the body assigned, admitted only while `require` (a point observation the device
 * read) still holds: the identity of the assignment is the mutation's result.
 */
export const assign = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), key: v.string(), value: v.string(), require: v.optional(v.any()) },
  returns: v.object({ bytes: v.bytes(), key: v.string() }),
  handler: async (ctx, args) => {
    const body = ctx.db.field("documents", args.id, "body");
    if (args.require !== undefined) await body.require(args.require, "operation");
    return await body.assign({ key: args.key, value: args.value });
  },
});
