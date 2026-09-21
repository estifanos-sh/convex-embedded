import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";
import { paginator } from "convex-helpers/server/pagination";

import schema from "./schema";
import { mutation, query } from "./server";

const MAX_PAGE = 1_024;

export const read = query({
  args: {
    state: v.optional(v.union(v.literal("referenced"), v.literal("unreferenced"))),
    updatedBefore: v.optional(v.number()),
    paginationOpts: paginationOptsValidator,
  },
  returns: v.object({
    page: v.array(
      v.object({
        storageId: v.string(),
        references: v.number(),
        version: v.number(),
        updatedAt: v.number(),
      }),
    ),
    isDone: v.boolean(),
    continueCursor: v.string(),
  }),
  handler: async (ctx, args) => {
    const { paginationOpts } = args;
    if (!Number.isSafeInteger(paginationOpts.numItems) || paginationOpts.numItems < 1) {
      throw new Error("paginationOpts.numItems must be a positive integer.");
    }
    const numItems = Math.min(paginationOpts.numItems, MAX_PAGE);
    const rows = await paginator(ctx.db, schema)
      .query("files")
      .withIndex("by_storageid")
      .filterWith(
        async (file) =>
          (args.state === undefined ||
            (args.state === "referenced" ? file.references > 0 : file.references === 0)) &&
          (args.updatedBefore === undefined || file.updatedAt < args.updatedBefore),
      )
      // The row cap defaults to the page, so a filtered read cannot scan past it.
      .paginate({
        ...paginationOpts,
        numItems,
        maximumRowsRead: paginationOpts.maximumRowsRead ?? numItems + 1,
      });
    return {
      isDone: rows.isDone,
      continueCursor: rows.continueCursor,
      page: rows.page.map((file) => ({
        storageId: file.storageId,
        references: file.references,
        version: file.version,
        updatedAt: file.updatedAt,
      })),
    };
  },
});

export const remove = mutation({
  args: { storageId: v.string(), expectedVersion: v.number() },
  returns: v.object({
    deletion: v.union(
      v.literal("deleted"),
      v.literal("missing"),
      v.literal("referenced"),
      v.literal("changed"),
    ),
  }),
  handler: async (ctx, args) => {
    const file = await ctx.db
      .query("files")
      .withIndex("by_storageid", (q) => q.eq("storageId", args.storageId))
      .unique();
    if (!file) return { deletion: "missing" as const };
    if (file.references !== 0) return { deletion: "referenced" as const };
    if (file.version !== args.expectedVersion) return { deletion: "changed" as const };
    await ctx.db.delete("files", file._id);
    return { deletion: "deleted" as const };
  },
});
