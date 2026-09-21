import { Ledger, MAX_SETTLEMENT_PRUNE } from "./ledger";
import type { Doc, MutationCtx, QueryCtx } from "./server";

type Replica = Doc<"replicas">;

/** A replica's delivery identity: a nonzero lowercase 32-hex string. */
export class ReplicaId {
  static decode(this: void, input: string): string | undefined {
    return /^[0-9a-f]{32}$/.test(input) && input !== "00000000000000000000000000000000"
      ? input
      : undefined;
  }
}

/** The replicas a server identity has pushed from, with how far each has seen and consumed. */
export class Replicas<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  read(identity: string | undefined, replicaId: string): Promise<Replica | null> {
    if (ReplicaId.decode(replicaId) === undefined) {
      throw new Error("Replica ID must be a nonzero lowercase 32-hex value.");
    }
    return this.ctx.db
      .query("replicas")
      .withIndex("by_identity_and_replicaid", (q) =>
        q.eq("identity", identity).eq("replicaId", replicaId),
      )
      .unique();
  }

  /**
   * Advance a replica's progress and reclaim what it has consumed. Progress alone (no `seenSeq`)
   * can only move a replica that already exists, and it cannot consume past what that replica
   * has seen.
   */
  async progress(
    this: Replicas<MutationCtx>,
    identity: string | undefined,
    replicaId: string,
    seenSeq: bigint | undefined,
    consumedSeq: bigint,
  ): Promise<Replica | null> {
    if (consumedSeq < 0n || (seenSeq !== undefined && seenSeq < 0n)) {
      throw new Error("Replica progress sequences must be non-negative.");
    }
    if (seenSeq !== undefined && consumedSeq >= seenSeq) {
      throw new Error("Replica consumed sequence cannot include the current mutation.");
    }
    const replica = await this.read(identity, replicaId);
    const progress =
      seenSeq === undefined
        ? replica === null
          ? undefined
          : { seen: replica.seenSeq, acknowledged: min(consumedSeq, replica.seenSeq) }
        : { seen: max(replica?.seenSeq, seenSeq), acknowledged: consumedSeq };
    if (progress === undefined) return null;
    const nextSeen = progress.seen;
    const nextConsumed = max(replica?.consumedSeq, progress.acknowledged);
    if (nextSeen - nextConsumed > BigInt(MAX_SETTLEMENT_PRUNE)) {
      throw new Error("Replica progress exceeds the supported in-flight window.");
    }
    const ledger = new Ledger(this.ctx);
    if (replica === null) {
      const id = await this.ctx.db.insert("replicas", {
        ...(identity === undefined ? {} : { identity }),
        replicaId,
        seenSeq: nextSeen,
        consumedSeq: nextConsumed,
      });
      const inserted = await this.ctx.db.get("replicas", id);
      if (inserted === null) throw new Error("Replica progress was not stored.");
      if (consumedSeq > 0n) await ledger.prune(inserted);
      return inserted;
    }
    if (replica.seenSeq === nextSeen && replica.consumedSeq === nextConsumed) return replica;
    await this.ctx.db.patch("replicas", replica._id, {
      seenSeq: nextSeen,
      consumedSeq: nextConsumed,
    });
    const updated = { ...replica, seenSeq: nextSeen, consumedSeq: nextConsumed };
    if (nextConsumed > replica.consumedSeq) await ledger.prune(updated);
    return updated;
  }
}

const max = (left: bigint | undefined, right: bigint): bigint =>
  left === undefined || right > left ? right : left;
const min = (left: bigint, right: bigint): bigint => (left < right ? left : right);
