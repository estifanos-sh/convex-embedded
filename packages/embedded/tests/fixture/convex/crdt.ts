import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { api, components } from "./_generated/api";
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
    const document = await ctx.db.get(args.rowId);
    if (!document) throw new Error("Document not found.");
    return await ctx.runQuery(components.embedded.crdt.get, {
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
    return await ctx.runQuery(components.embedded.crdt.list, {
      where,
      paginationOpts: args.paginationOpts,
    });
  },
});

export const compact = remote.action({
  args: { rowId: v.id("documents"), field: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.runQuery(api.crdt.get, args);
    await ctx.runAction(components.embedded.crdt.compact, {
      table: "documents",
      rowId: args.rowId,
      field: args.field,
    });
    return null;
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
    return await ctx.runMutation(components.embedded.crdt.remove, {
      table: "documents",
      ...args,
    });
  },
});
