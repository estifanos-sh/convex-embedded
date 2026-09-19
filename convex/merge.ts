import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { components } from "./_generated/api";
import { remote } from "./embedded";

const removeResultValidator = v.object({ deleted: v.number(), isDone: v.boolean() });
const whereValidator = v.union(
  v.object({ rowId: v.id("documents") }),
  v.object({ detached: v.boolean() }),
);

export const get = remote.query({
  args: { rowId: v.id("documents"), field: v.string() },
  returns: v.any(),
  handler: async (ctx, args) => {
    if (!(await ctx.db.get(args.rowId))) throw new Error("Document not found.");
    return await ctx.runQuery(components.embedded.merge.get, {
      table: "documents",
      rowId: args.rowId,
      field: args.field,
    });
  },
});

export const list = remote.query({
  args: { where: v.optional(whereValidator), paginationOpts: paginationOptsValidator },
  returns: v.any(),
  handler: async (ctx, args) => {
    const where =
      args.where === undefined
        ? { table: "documents" }
        : "detached" in args.where
          ? { detached: args.where.detached }
          : { table: "documents", rowId: args.where.rowId };
    return await ctx.runQuery(components.embedded.merge.list, {
      where,
      paginationOpts: args.paginationOpts,
    });
  },
});

export const remove = remote.mutation({
  args: {
    rowId: v.id("documents"),
    field: v.string(),
    expectedEpoch: v.number(),
    numItems: v.number(),
  },
  returns: removeResultValidator,
  handler: async (ctx, args) => {
    return await ctx.runMutation(components.embedded.merge.remove, {
      table: "documents",
      ...args,
    });
  },
});
