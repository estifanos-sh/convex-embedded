import { type ObjectType, v } from "convex/values";

import {
  revisionOriginValidator,
  revisionPageValidator,
  revisionValidator,
} from "../contract/revision";
import { paginationOptsValidator } from "./model";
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
};
const replay = v.object({ mutationId: v.string(), ordinal: v.number(), createdAt: v.number() });
// `revId` is the content address the replicated function's runtime derives and adds to the call.
const created = { ...row, revId: v.optional(v.string()), replay: replay.optional() };
const retained = { ...created, origin: revisionOriginValidator };
const listed = {
  // `lineage` is the row as every replica names it, which the replicated function's runtime adds
  // to the call and the page binds its cursors to.
  where: v.object({ table: v.string(), rowId: v.string(), lineage: v.optional(v.string()) }),
  paginationOpts: paginationOptsValidator,
};
/** A page's run asks for each revision's row too, which it discloses to the replica. */
const disclose = { disclose: v.optional(v.boolean()) };
const disclosed = v.object({
  ...revisionValidator.fields,
  row: v.optional(v.object({ id: v.string(), fields: v.any() })),
});
const disclosedPage = v.object({ ...revisionPageValidator.fields, page: v.array(disclosed) });

export const revisionFunctions = {
  /** Retain a savepoint of the row's value, under the content address the call names. */
  create: {
    args: created,
    returns: revisionValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof created>, holder?: Holder) =>
      new Revisions(ctx, holder).create({ ...args, origin: "savepoint" }),
  },

  /**
   * Retain the row a mutation displaced, with why. A displaced version a retained revision of the
   * row already holds is that revision: a restore loses nothing and copies nothing.
   */
  retain: {
    args: retained,
    returns: revisionValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof retained>, holder?: Holder) =>
      new Revisions(ctx, holder).create(args),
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
};
