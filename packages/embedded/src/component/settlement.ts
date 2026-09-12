import type { DataModelFromSchemaDefinition, GenericMutationCtx } from "convex/server";

import schema from "./schema";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type MutationCtx = GenericMutationCtx<DataModel>;

interface MutationPosition {
  commitSeq: bigint;
  replicaId: string;
}

interface ReplicaProgress {
  consumedSeq: bigint;
  replicaId: string;
}

export const MAX_SETTLEMENT_PRUNE = 64;

const REPLICA_ID = /^[0-9a-f]{32}$/;

export function assertReplicaId(replicaId: string): void {
  if (!REPLICA_ID.test(replicaId) || replicaId === "00000000000000000000000000000000") {
    throw new Error("Replica ID must be a nonzero lowercase 32-hex value.");
  }
}

export function isReclaimable(
  mutation: MutationPosition,
  replica: ReplicaProgress | null | undefined,
): boolean {
  return replica?.replicaId === mutation.replicaId && mutation.commitSeq <= replica.consumedSeq;
}

export async function settlementsPrune(
  ctx: MutationCtx,
  replica: DataModel["replicas"]["document"],
  limit: number = MAX_SETTLEMENT_PRUNE,
): Promise<number> {
  const candidates = await ctx.db
    .query("mutations")
    .withIndex("by_identity_and_replica_and_commitseq", (q) =>
      q
        .eq("identity", replica.identity)
        .eq("replicaId", replica.replicaId)
        .lte("commitSeq", replica.consumedSeq),
    )
    .take(limit);
  let deleted = 0;
  for (const candidate of candidates) {
    if (isReclaimable(candidate, replica)) {
      await ctx.db.delete("mutations", candidate._id);
      deleted += 1;
    }
  }
  return deleted;
}
