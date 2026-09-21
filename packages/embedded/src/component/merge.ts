import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";
import { paginator } from "convex-helpers/server/pagination";

import { Fields } from "./merge/field";
import { deleteResultValidator, mergeValueValidator } from "./model";
import schema from "./schema";
import { mutation, query } from "./server";

const MAX_REMOVE = 1_024;

const mergeWhereValidator = v.union(
  v.object({ table: v.string(), rowId: v.string() }),
  v.object({ table: v.string() }),
  v.object({ detached: v.boolean() }),
);

export const get = query({
  args: { table: v.string(), rowId: v.string(), field: v.string() },
  returns: v.union(mergeValueValidator, v.null()),
  handler: async (ctx, args) => {
    const fields = new Fields(ctx);
    const field = await fields.read(args);
    return field ? await fields.value(field) : null;
  },
});

export const list = query({
  args: { where: v.optional(mergeWhereValidator), paginationOpts: paginationOptsValidator },
  returns: v.object({
    page: v.array(mergeValueValidator),
    isDone: v.boolean(),
    continueCursor: v.string(),
  }),
  handler: async (ctx, args) => {
    const { where } = args;
    const table = paginator(ctx.db, schema).query("fields");
    const stream =
      where === undefined
        ? table
        : "detached" in where
          ? table.withIndex("by_detached_and_updatedat", (q) => q.eq("detached", where.detached))
          : "rowId" in where
            ? table.withIndex("by_table_and_rowid_and_field", (q) =>
                q.eq("table", where.table).eq("rowId", where.rowId),
              )
            : table.withIndex("by_table_and_key", (q) => q.eq("table", where.table));
    const fields = new Fields(ctx);
    const rows = await stream.paginate(args.paginationOpts);
    return {
      page: await Promise.all(rows.page.map((field) => fields.value(field))),
      isDone: rows.isDone,
      continueCursor: rows.continueCursor,
    };
  },
});

export const remove = mutation({
  args: {
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    expectedEpoch: v.number(),
    numItems: v.number(),
  },
  returns: deleteResultValidator,
  handler: async (ctx, args) => {
    if (!Number.isSafeInteger(args.numItems) || args.numItems < 1) {
      throw new Error("numItems must be a positive integer.");
    }
    const fields = new Fields(ctx);
    const field = await fields.read(args);
    if (!field) return { deleted: 0, isDone: true };
    return await fields.remove(field, args.expectedEpoch, Math.min(args.numItems, MAX_REMOVE));
  },
});
