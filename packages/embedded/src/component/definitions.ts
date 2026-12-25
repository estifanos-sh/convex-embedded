import { type ObjectType, v } from "convex/values";

import {
  revisionNoticeValidator,
  revisionPageValidator,
  revisionPlacedPageValidator,
  revisionRefusedPageValidator,
  revisionRowValidator,
  revisionStandingValidator,
} from "../contract/revision";
import { paginationOptsValidator } from "./model";
import { Revisions } from "./revision";
import type { MutationCtx, QueryCtx } from "./server";

// docs/spec/runtime/modules.yaml, References

export const at = { table: v.string(), rowId: v.string(), revId: v.string() };
/** docs/spec/mutations/revisions.yaml, Kept */
const removed = {
  revId: v.string(),
  of: v.object({ subject: v.literal("row"), table: v.string(), rowId: v.string() }),
};
/** docs/spec/mutations/revisions.yaml, Refused */
const dismissed = { revId: v.string() };

const row = {
  table: v.string(),
  rowId: v.string(),
  value: v.any().optional(),
  deleted: v.boolean(),
  // docs/spec/mutations/revisions.yaml, Scope
  scope: v.string().optional(),
};
const replay = v.object({ mutationId: v.string(), createdAt: v.number() });
// docs/spec/mutations/revisions.yaml, Content
const created = { ...row, revId: v.optional(v.string()), replay: replay.optional() };
const retained = { ...created, origin: revisionStandingValidator };
const listed = {
  // docs/spec/fields/lineage.yaml, Row
  where: v.object({
    table: v.string(),
    rowId: v.string(),
    lineage: v.optional(v.string()),
    hosted: v.optional(v.string()),
  }),
  paginationOpts: paginationOptsValidator(),
};
// docs/spec/mutations/revisions.yaml, Newest
const newest = { table: v.string(), rowIds: v.array(v.string()) };
// docs/spec/mutations/revisions.yaml, Scope
const scoped = { table: v.string(), scope: v.string() };
// docs/spec/mutations/revisions.yaml, Refused
const refused = { paginationOpts: paginationOptsValidator() };
const noticed = { place: v.string() };
const placed = {
  place: v.string(),
  lineage: v.optional(v.string()),
  hosted: v.optional(v.string()),
  paginationOpts: paginationOptsValidator(),
};
/** docs/spec/mutations/revisions.yaml, Replicas */
const disclose = { disclose: v.optional(v.boolean()) };
const disclosed = v.object({
  ...revisionRowValidator.fields,
  row: v.optional(v.object({ id: v.string(), fields: v.any() })),
});
const disclosedPage = v.object({ ...revisionPageValidator.fields, page: v.array(disclosed) });

export const revisionFunctions = {
  /** docs/spec/mutations/revisions.yaml, Content */
  create: {
    args: created,
    returns: revisionRowValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof created>) =>
      new Revisions(ctx).create({ ...args, origin: "savepoint" }),
  },

  /** docs/spec/mutations/revisions.yaml, Restore */
  retain: {
    args: retained,
    returns: revisionRowValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof retained>) =>
      new Revisions(ctx).create(args),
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

  /** docs/spec/mutations/revisions.yaml, Newest */
  newest: {
    args: { ...newest, ...disclose },
    returns: v.array(v.union(disclosed, v.null())),
    handler: (ctx: QueryCtx, args: ObjectType<typeof newest> & ObjectType<typeof disclose>) =>
      new Revisions(ctx).newest(args.table, args.rowIds, args.disclose),
  },

  /** docs/spec/mutations/revisions.yaml, Scope */
  scoped: {
    args: { ...scoped, ...disclose },
    returns: v.union(disclosed, v.null()),
    handler: (ctx: QueryCtx, args: ObjectType<typeof scoped> & ObjectType<typeof disclose>) =>
      new Revisions(ctx).scoped(args.table, args.scope, args.disclose),
  },

  restore: {
    args: at,
    returns: revisionRowValidator,
    handler: (ctx: MutationCtx, args: ObjectType<typeof at>) =>
      new Revisions(ctx).restore(args.table, args.rowId, args.revId),
  },

  /** docs/spec/mutations/revisions.yaml, Refused */
  refused: {
    args: refused,
    returns: revisionRefusedPageValidator,
    handler: (ctx: QueryCtx, args: ObjectType<typeof refused>) =>
      new Revisions(ctx).refused(args.paginationOpts),
  },

  /** docs/spec/mutations/revisions.yaml, Refused */
  placed: {
    args: placed,
    returns: revisionPlacedPageValidator,
    handler: (ctx: QueryCtx, args: ObjectType<typeof placed>) =>
      new Revisions(ctx).placed(args.place, args.paginationOpts, args.lineage, args.hosted),
  },

  /** docs/spec/mutations/revisions.yaml, Refused */
  notice: {
    args: noticed,
    returns: v.union(revisionNoticeValidator, v.null()),
    handler: (ctx: QueryCtx, args: ObjectType<typeof noticed>) =>
      new Revisions(ctx).notice(args.place),
  },

  /** docs/spec/mutations/revisions.yaml, Kept */
  remove: {
    args: removed,
    returns: v.null(),
    handler: (ctx: MutationCtx, args: ObjectType<typeof removed>) =>
      new Revisions(ctx).remove(args.revId, args.of),
  },

  /** docs/spec/mutations/revisions.yaml, Refused */
  dismiss: {
    args: dismissed,
    returns: v.null(),
    handler: (ctx: MutationCtx, args: ObjectType<typeof dismissed>) =>
      new Revisions(ctx).dismiss(args.revId),
  },
};
