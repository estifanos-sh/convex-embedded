import type { Infer } from "convex/values";

import type { settlementValidator } from "./model";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { read as readTime } from "./time";

type Settlement = Infer<typeof settlementValidator>;
type Mutation = Doc<"mutations">;
type Replay = Doc<"replays">;

export const MAX_SETTLEMENT_PRUNE = 64;
const REPLAY_SWEEP_SLICE = 8;
/** How long a request's ledger row outlives it; a retry of the request after this is a new push. */
const REPLAY_TTL_MS = 60_000;

/**
 * The settled mutations of every replica and the requests they arrived on. A settled mutation is
 * held until its replica reports it consumed; a request's row is held for its replay window.
 */
export class Ledger<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** Whether a settled mutation's replica has consumed it. */
  static reclaimable(
    this: void,
    mutation: { commitSeq: bigint; replicaId: string },
    replica: { consumedSeq: bigint; replicaId: string } | null | undefined,
  ): boolean {
    return replica?.replicaId === mutation.replicaId && mutation.commitSeq <= replica.consumedSeq;
  }

  replay(identity: string | undefined, replayId: string): Promise<Mutation | null> {
    return this.ctx.db
      .query("mutations")
      .withIndex("by_identity_and_replayid", (q) =>
        q.eq("identity", identity).eq("replayId", replayId),
      )
      .unique();
  }

  logical(identity: string | undefined, mutationId: string): Promise<Mutation | null> {
    return this.ctx.db
      .query("mutations")
      .withIndex("by_identity_and_mutationid", (q) =>
        q.eq("identity", identity).eq("mutationId", mutationId),
      )
      .order("desc")
      .first();
  }

  token(tokenHash: string): Promise<Replay | null> {
    return this.ctx.db
      .query("replays")
      .withIndex("by_tokenhash", (q) => q.eq("tokenHash", tokenHash))
      .unique();
  }

  /** Record a settlement against its replica, and the request it arrived on when that is new. */
  async write(
    this: Ledger<MutationCtx>,
    request: {
      replicaId: string;
      commitSeq: bigint;
      replayId: string;
      fingerprint: string;
      logicalFingerprint: string;
      identity?: string;
      tokenHash: string;
    },
    settlement: Settlement,
    token: Replay | null,
  ): Promise<void> {
    await this.ctx.db.insert("mutations", {
      replicaId: request.replicaId,
      commitSeq: request.commitSeq,
      mutationId: settlement.mutationId,
      replayId: request.replayId,
      fingerprint: request.fingerprint,
      logicalFingerprint: request.logicalFingerprint,
      settlement,
      ...(request.identity === undefined ? {} : { identity: request.identity }),
    });
    if (token) return;
    await this.ctx.db.insert("replays", {
      tokenHash: request.tokenHash,
      fingerprint: request.fingerprint,
      replicaId: request.replicaId,
      mutationId: settlement.mutationId,
      expiresAt: readTime() + REPLAY_TTL_MS,
    });
  }

  /** Delete up to `limit` of the replica's consumed settlements; the count deleted. */
  async prune(
    this: Ledger<MutationCtx>,
    replica: Doc<"replicas">,
    limit: number = MAX_SETTLEMENT_PRUNE,
  ): Promise<number> {
    const candidates = await this.ctx.db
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
      if (Ledger.reclaimable(candidate, replica)) {
        await this.ctx.db.delete("mutations", candidate._id);
        deleted += 1;
      }
    }
    return deleted;
  }

  /** Retire request rows past their window. Off the push path: a sweep reads the whole expired range. */
  async sweep(this: Ledger<MutationCtx>): Promise<void> {
    const expired = await this.ctx.db
      .query("replays")
      .withIndex("by_expiresat", (q) => q.lt("expiresAt", readTime()))
      .take(REPLAY_SWEEP_SLICE);
    for (const replay of expired) await this.ctx.db.delete("replays", replay._id);
  }
}
