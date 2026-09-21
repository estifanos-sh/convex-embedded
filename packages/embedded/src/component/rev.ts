import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import {
  revisionOriginValidator,
  revisionPageValidator,
  revisionStatusValidator,
  revisionValidator,
} from "../contract/revision";
import { snapshotValidator } from "./model";
import { Revisions } from "./revision";
import { internalQuery, mutation, query } from "./server";

const at = { table: v.string(), rowId: v.string(), revId: v.string() };

const row = {
  table: v.string(),
  rowId: v.string(),
  value: v.optional(v.any()),
  deleted: v.boolean(),
  snapshots: v.optional(v.array(snapshotValidator)),
};
const replay = v.object({ mutationId: v.string(), ordinal: v.number(), createdAt: v.number() });

/**
 * Retain a savepoint. One folded from the row's live fields dedups against an equal one; a
 * savepoint that carries its snapshots or its replay identity is recorded as given.
 */
export const create = mutation({
  args: { ...row, replay: v.optional(replay) },
  returns: revisionValidator,
  handler: (ctx, args) =>
    new Revisions(ctx).create({
      ...args,
      origin: "savepoint",
      idempotent: args.replay === undefined && args.snapshots === undefined,
    }),
});

/** Retain the row a mutation displaced, with why. */
export const retain = mutation({
  args: { ...row, origin: revisionOriginValidator },
  returns: revisionValidator,
  handler: (ctx, args) => new Revisions(ctx).create(args),
});

export const restoreRead = internalQuery({
  args: at,
  returns: v.array(snapshotValidator),
  handler: (ctx, args) => new Revisions(ctx).snapshots(args.table, args.rowId, args.revId),
});

export const get = query({
  args: at,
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
  args: at,
  returns: revisionValidator,
  handler: (ctx, args) => new Revisions(ctx).restore(args.table, args.rowId, args.revId),
});

export const remove = mutation({
  args: { ...at, numItems: v.number() },
  returns: v.object({ deleted: v.number(), isDone: v.boolean() }),
  handler: (ctx, args) =>
    new Revisions(ctx).remove(args.table, args.rowId, args.revId, args.numItems),
});
