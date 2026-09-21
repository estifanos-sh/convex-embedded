import { v } from "convex/values";
import { paginator } from "convex-helpers/server/pagination";

import { identityKey } from "./identity";
import { Ledger } from "./ledger";
import { deleteResultValidator } from "./model";
import { componentPaginationOptsValidator, pageOptions } from "./pagination";
import { Replicas } from "./replica";
import schema from "./schema";
import { mutation, query } from "./server";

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
    const identity = await identityKey(args.identity);
    const replica = await new Replicas(ctx).read(identity, args.replicaId);
    const rows = await paginator(ctx.db, schema)
      .query("mutations")
      .withIndex("by_identity_and_replica_and_commitseq", (q) =>
        q.eq("identity", identity).eq("replicaId", args.replicaId),
      )
      .order("desc")
      .map(async (row) => ({
        mutationId: row.mutationId,
        replicaId: row.replicaId,
        commitSeq: row.commitSeq,
        outcome: outcome(row.settlement.outcome),
        reclaimable: Ledger.reclaimable(row, replica),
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
    const identity = await identityKey(args.identity);
    const replica = await new Replicas(ctx).read(identity, args.replicaId);
    if (replica === null) return { deleted: 0, isDone: true };
    const limit = clamp(args.numItems);
    const deleted = await new Ledger(ctx).prune(replica, limit);
    return { deleted, isDone: deleted < limit };
  },
});

export { deletion as delete };

/** A rebase never reaches the ledger: a listed settlement is one of the other three. */
function outcome(
  value: "applied" | "conflict" | "rejected" | "rebase",
): "applied" | "conflict" | "rejected" {
  if (value === "rebase") throw new Error("A rebase settlement is not retained in the ledger.");
  return value;
}

function clamp(value: number): number {
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new Error("numItems must be a positive integer.");
  }
  return Math.min(value, 64);
}
