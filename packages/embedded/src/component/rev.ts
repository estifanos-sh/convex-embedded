import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import {
  revisionOriginValidator,
  revisionPageValidator,
  revisionStatusValidator,
  revisionValidator,
} from "../contract/revision";
import { deleteResultValidator, mergeKindValidator } from "./model";
import { Revisions } from "./revision";
import { internalMutation, internalQuery, mutation, query } from "./server";

const snapshot = v.object({
  field: v.string(),
  kind: mergeKindValidator,
  bytes: v.bytes(),
  hash: v.string(),
});
const row = {
  table: v.string(),
  rowId: v.string(),
  value: v.optional(v.any()),
  deleted: v.boolean(),
};
const retainedOrigin = v.union(
  v.literal("conflict"),
  v.literal("rejected"),
  v.literal("displaced"),
  v.literal("delete"),
);

export const create = mutation({
  args: row,
  returns: revisionValidator,
  handler: (ctx, args) =>
    new Revisions(ctx).create({ ...args, origin: "savepoint", idempotent: true }),
});
export const createReplay = mutation({
  args: {
    ...row,
    replay: v.object({ mutationId: v.string(), ordinal: v.number(), createdAt: v.number() }),
    snapshots: v.optional(v.array(snapshot)),
  },
  returns: revisionValidator,
  handler: (ctx, args) => new Revisions(ctx).create({ ...args, origin: "savepoint" }),
});
export const createLocal = internalMutation({
  args: { ...row, snapshots: v.array(snapshot) },
  returns: revisionValidator,
  handler: (ctx, args) => new Revisions(ctx).create({ ...args, origin: "savepoint" }),
});
export const retain = mutation({
  args: { ...row, origin: retainedOrigin, snapshots: v.optional(v.array(snapshot)) },
  returns: revisionValidator,
  handler: (ctx, args) => new Revisions(ctx).create(args),
});
export const retainLocal = internalMutation({
  args: { ...row, origin: retainedOrigin, snapshots: v.array(snapshot) },
  returns: revisionValidator,
  handler: (ctx, args) => new Revisions(ctx).create(args),
});

export const restoreRead = internalQuery({
  args: { table: v.string(), rowId: v.string(), revId: v.string() },
  returns: v.array(snapshot),
  handler: (ctx, args) => new Revisions(ctx).snapshots(args.table, args.rowId, args.revId),
});

export const get = query({
  args: { table: v.string(), rowId: v.string(), revId: v.string() },
  returns: v.union(revisionValidator, v.null()),
  handler: (ctx, args) => new Revisions(ctx).get(args.table, args.rowId, args.revId),
});
export const list = query({
  args: {
    where: v.optional(
      v.object({
        table: v.optional(v.string()),
        rowId: v.optional(v.string()),
        origin: v.optional(revisionOriginValidator),
        status: v.optional(revisionStatusValidator),
        createdBefore: v.optional(v.number()),
      }),
    ),
    paginationOpts: paginationOptsValidator,
  },
  returns: revisionPageValidator,
  handler: (ctx, args) => new Revisions(ctx).list(args.where ?? {}, args.paginationOpts),
});

export const restore = mutation({
  args: { table: v.string(), rowId: v.string(), revId: v.string() },
  returns: revisionValidator,
  handler: (ctx, args) => new Revisions(ctx).restore(args.table, args.rowId, args.revId),
});

export const remove = mutation({
  args: { table: v.string(), rowId: v.string(), revId: v.string(), numItems: v.number() },
  returns: deleteResultValidator,
  handler: (ctx, args) =>
    new Revisions(ctx).remove(args.table, args.rowId, args.revId, args.numItems),
});
