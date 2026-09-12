import type { DataModelFromSchemaDefinition, MutationBuilder, QueryBuilder } from "convex/server";
import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";
import { paginator } from "convex-helpers/server/pagination";

import { identityKey } from "./identity";
import { deleteResult, deleteResultValidator } from "./model";
import { componentPaginationOptsValidator, pageOptions } from "./pagination";
import schema from "./schema";
import { assertReplicaId, isReclaimable, settlementsPrune } from "./settlement";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
const query = queryGeneric as QueryBuilder<DataModel, "public">;
const mutation = mutationGeneric as MutationBuilder<DataModel, "public">;

const identitySelectorValidator = v.union(
  v.object({ tokenIdentifier: v.string() }),
  v.object({ identityKey: v.string() }),
);

export const read = query({
  args: {
    identity: identitySelectorValidator,
    replicaId: v.string(),
    paginationOpts: componentPaginationOptsValidator,
  },
  returns: v.object({
    page: v.array(
      v.object({
        mutationId: v.string(),
        replicaId: v.string(),
        commitSeq: v.int64(),
        outcome: v.union(v.literal("applied"), v.literal("conflict"), v.literal("rejected")),
        reclaimable: v.boolean(),
      }),
    ),
    isDone: v.boolean(),
    continueCursor: v.string(),
  }),
  handler: async (ctx, args) => {
    assertReplicaId(args.replicaId);
    const identity = await identityKey(args.identity);
    const replica = await ctx.db
      .query("replicas")
      .withIndex("by_identity_and_replicaid", (q) =>
        q.eq("identity", identity).eq("replicaId", args.replicaId),
      )
      .unique();
    const database = paginator(ctx.db, schema);
    const rows = await database
      .query("mutations")
      .withIndex("by_identity_and_replica_and_commitseq", (q) =>
        q.eq("identity", identity).eq("replicaId", args.replicaId),
      )
      .order("desc")
      .map(async (row) => ({
        mutationId: row.mutationId,
        replicaId: row.replicaId,
        commitSeq: row.commitSeq,
        outcome: row.settlement.outcome as "applied" | "conflict" | "rejected",
        reclaimable: isReclaimable(row, replica),
      }))
      .paginate(pageOptions(args.paginationOpts, clamp(args.paginationOpts.numItems)));
    return { page: rows.page, isDone: rows.isDone, continueCursor: rows.continueCursor };
  },
});

const deletion = mutation({
  args: {
    identity: identitySelectorValidator,
    replicaId: v.string(),
    numItems: v.number(),
  },
  returns: deleteResultValidator,
  handler: async (ctx, args) => {
    assertReplicaId(args.replicaId);
    const identity = await identityKey(args.identity);
    const replica = await ctx.db
      .query("replicas")
      .withIndex("by_identity_and_replicaid", (q) =>
        q.eq("identity", identity).eq("replicaId", args.replicaId),
      )
      .unique();
    if (replica === null) return deleteResult(0, true);
    const limit = clamp(args.numItems);
    const deleted = await settlementsPrune(ctx, replica, limit);
    return deleteResult(deleted, deleted < limit);
  },
});

export { deletion as delete };

function clamp(value: number): number {
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new Error("numItems must be a positive integer.");
  }
  return Math.min(value, 64);
}
