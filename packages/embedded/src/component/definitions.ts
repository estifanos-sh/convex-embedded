import { type ObjectType, v } from "convex/values";

import {
  revisionOriginValidator,
  revisionPageValidator,
  revisionValidator,
} from "../contract/revision";
import { paginationOptsValidator, snapshotValidator } from "./model";
import { Revisions } from "./revision";
import type { MutationCtx, QueryCtx } from "./server";

// The `rev` module's functions as plain definitions: the deployment registers them with Convex's
// builders (`rev.ts`), and a replica runs them in-process without `convex/server` (`local.ts`).

export const at = { table: v.string(), rowId: v.string(), revId: v.string() };

const row = {
  table: v.string(),
  rowId: v.string(),
  value: v.any().optional(),
  deleted: v.boolean(),
  snapshots: v.array(snapshotValidator).optional(),
};
const replay = v.object({ mutationId: v.string(), ordinal: v.number(), createdAt: v.number() });
const created = { ...row, replay: replay.optional() };
const retained = { ...row, origin: revisionOriginValidator, replay: replay.optional() };
const listed = {
  where: v.object({ table: v.string(), rowId: v.string() }),
  paginationOpts: paginationOptsValidator,
};
const removed = { ...at, numItems: v.number() };

export const revisionFunctions = {
  /**
   * Retain a savepoint. One folded from the row's live fields dedups against an equal one; a
   * savepoint that carries its snapshots or its replay identity is recorded as given.
   */
  create: {
    args: created,
    returns: revisionValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof created>) =>
      new Revisions(ctx).create({
        ...args,
        origin: "savepoint",
        idempotent: args.replay === undefined && args.snapshots === undefined,
      }),
  },

  /**
   * Retain the row a mutation displaced, with why. A displaced version a retained revision of the
   * row already holds is that revision: a restore loses nothing and copies nothing.
   */
  retain: {
    args: retained,
    returns: revisionValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof retained>) =>
      new Revisions(ctx).create({ ...args, idempotent: args.origin === "displaced" }),
  },

  restoreRead: {
    args: at,
    returns: v.array(snapshotValidator),
    handler: (ctx: QueryCtx, args: ObjectType<typeof at>) =>
      new Revisions(ctx).snapshots(args.table, args.rowId, args.revId),
  },

  get: {
    args: at,
    returns: v.union(revisionValidator, v.null()),
    handler: (ctx: QueryCtx, args: ObjectType<typeof at>) =>
      new Revisions(ctx).get(args.table, args.rowId, args.revId),
  },

  list: {
    args: listed,
    returns: revisionPageValidator,
    handler: (ctx: QueryCtx, args: ObjectType<typeof listed>) =>
      new Revisions(ctx).list(args.where, args.paginationOpts),
  },

  restore: {
    args: at,
    returns: revisionValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof at>) =>
      new Revisions(ctx).restore(args.table, args.rowId, args.revId),
  },

  remove: {
    args: removed,
    returns: v.object({ deleted: v.number(), isDone: v.boolean() }),
    handler: (ctx: MutationCtx, args: ObjectType<typeof removed>) =>
      new Revisions(ctx).remove(args.table, args.rowId, args.revId, args.numItems),
  },
};
