import { type ObjectType, v } from "convex/values";

import {
  revisionOriginValidator,
  revisionPageValidator,
  revisionValidator,
} from "../contract/revision";
import { paginationOptsValidator, snapshotValidator } from "./model";
import { Revisions, type Holder } from "./revision";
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
const removePass = { revId: v.string(), limit: v.number() };
/** A page's run asks for each revision's row too, which it discloses to the replica. */
const disclose = { disclose: v.optional(v.boolean()) };
const disclosed = v.object({
  ...revisionValidator.fields,
  row: v.optional(v.object({ id: v.string(), fields: v.any() })),
});
const disclosedPage = v.object({ ...revisionPageValidator.fields, page: v.array(disclosed) });

export const revisionFunctions = {
  /**
   * Retain a savepoint. One folded from the row's live fields dedups against an equal one; a
   * savepoint that carries its snapshots or its replay identity is recorded as given.
   */
  create: {
    args: created,
    returns: revisionValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof created>, holder?: Holder) =>
      new Revisions(ctx, holder).create({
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
    handler: (ctx: MutationCtx, args: ObjectType<typeof retained>, holder?: Holder) =>
      new Revisions(ctx, holder).create({ ...args, idempotent: args.origin === "displaced" }),
  },

  restoreRead: {
    args: at,
    returns: v.array(snapshotValidator),
    handler: (ctx: QueryCtx, args: ObjectType<typeof at>) =>
      new Revisions(ctx).snapshots(args.table, args.rowId, args.revId),
  },

  get: {
    args: { ...at, ...disclose },
    returns: v.union(disclosed, v.null()),
    handler: (ctx: QueryCtx, args: ObjectType<typeof at> & ObjectType<typeof disclose>) =>
      new Revisions(ctx).get(args.table, args.rowId, args.revId, args.disclose),
  },

  list: {
    args: { ...listed, ...disclose },
    returns: disclosedPage,
    handler: (ctx: QueryCtx, args: ObjectType<typeof listed> & ObjectType<typeof disclose>) =>
      new Revisions(ctx).list(args.where, args.paginationOpts, args.disclose),
  },

  restore: {
    args: at,
    returns: revisionValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof at>, holder?: Holder) =>
      new Revisions(ctx, holder).restore(args.table, args.rowId, args.revId),
  },

  remove: {
    args: at,
    returns: v.null(),
    handler: (ctx: MutationCtx, args: ObjectType<typeof at>, holder?: Holder) =>
      new Revisions(ctx, holder).remove(args.table, args.rowId, args.revId),
  },
  removePass: {
    args: removePass,
    returns: v.null(),
    handler: async (ctx: MutationCtx, args: ObjectType<typeof removePass>, holder?: Holder) => {
      await new Revisions(ctx, holder).removePass(args.revId, args.limit);
      return null;
    },
  },
};
