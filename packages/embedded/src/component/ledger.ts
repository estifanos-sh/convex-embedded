import type { WithoutSystemFields } from "convex/server";
import { ConvexError, type Infer } from "convex/values";

import { Meter } from "./meter";
import type { settlementValidator } from "./model";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { hostedError } from "../lib/error";
import { DocumentSize } from "../lib/size";
import { TableNumber } from "../lib/table";
import { Numbers } from "../server/numbers";
import { Value } from "../runtime/value";
import { LIMITS } from "../lib/limits";

type Settlement = Infer<typeof settlementValidator>;
type Mutation = Doc<"mutations">;
type Replay = Doc<"replays">;

/** How many consumed settlements one push reclaims; the rest go with the pushes after it. */
const PRUNE_SLICE = 64;
/** Bytes one progress's reclaim reads of its push's transaction, past which it stops. */
const PRUNE_BYTES = 1024 * 1024;

/** A replica's delivery identity: a nonzero lowercase 32-hex string. */
export class ReplicaId {
  static decode(this: void, input: string): string | undefined {
    return /^[0-9a-f]{32}$/.test(input) && input !== "00000000000000000000000000000000"
      ? input
      : undefined;
  }
}

/**
 * The settled mutations of every replica a server identity has pushed from, how far each replica
 * has seen and consumed, and the requests the pushes arrived on. A settled mutation, and the row
 * of the request it arrived on, is held until its replica reports it consumed.
 */
export class Ledger<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  replica(identity: string | undefined, replicaId: string): Promise<Doc<"replicas"> | null> {
    if (ReplicaId.decode(replicaId) === undefined) {
      throw new ConvexError({
        code: "EMBEDDED_INVALID_REPLICA_ID",
        message: "Replica ID must be a nonzero lowercase 32-hex value.",
      });
    }
    return this.ctx.db
      .query("replicas")
      .withIndex("by_identity_and_replicaid", (q) =>
        q.eq("identity", identity).eq("replicaId", replicaId),
      )
      .unique();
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
  ): Promise<Settlement> {
    const row = Ledger.#row(request, settlement);
    const stored = await this.#bounded(row);
    await this.ctx.db.insert("mutations", stored);
    if (token) return stored.settlement;
    await this.ctx.db.insert("replays", {
      tokenHash: request.tokenHash,
      fingerprint: request.fingerprint,
      replicaId: request.replicaId,
      mutationId: settlement.mutationId,
    });
    return stored.settlement;
  }

  static #row(
    request: Parameters<Ledger<MutationCtx>["write"]>[0],
    settlement: Settlement,
  ): WithoutSystemFields<Mutation> {
    return {
      replicaId: request.replicaId,
      commitSeq: request.commitSeq,
      mutationId: settlement.mutationId,
      replayId: request.replayId,
      fingerprint: request.fingerprint,
      logicalFingerprint: request.logicalFingerprint,
      settlement,
      ...(request.identity === undefined ? {} : { identity: request.identity }),
    };
  }

  /**
   * The row as the ledger can hold it within Convex's document bounds, its nesting and its size.
   * A rejection whose `ConvexError` data would carry its row past either settles refused instead,
   * `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's own text and no data, so the commit
   * never fails untyped. The row's id has its table's number's length, read off the first row's
   * `_id` only when the size bound depends on it, as a hosted insert reads it; an empty table
   * measures with the shortest, which never refuses what Convex accepts.
   */
  async #bounded(
    this: Ledger<MutationCtx>,
    row: WithoutSystemFields<Mutation>,
  ): Promise<WithoutSystemFields<Mutation>> {
    const { settlement } = row;
    if (settlement.outcome !== "rejected" || !("data" in settlement.error)) return row;
    const { bytes, nesting } = Value.measure(row);
    const sized = (length: number) => DocumentSize.refusal(bytes + DocumentSize.id(length));
    let refusal = Value.nested(nesting);
    if (refusal === undefined && sized(LIMITS.longestId) !== undefined) {
      refusal = sized(LIMITS.shortestId);
      if (refusal === undefined) {
        const number = await Numbers.of(this.ctx.db, "mutations");
        if (number !== undefined) refusal = sized(TableNumber.length(number));
      }
    }
    if (refusal === undefined) return row;
    return {
      ...row,
      settlement: {
        ...settlement,
        error: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", reason: refusal },
      },
    };
  }

  /**
   * Advance a replica's progress and reclaim what it has consumed. Progress alone (no `seenSeq`)
   * can only move a replica that already exists, and it cannot consume past what that replica
   * has seen.
   */
  async progress(
    this: Ledger<MutationCtx>,
    identity: string | undefined,
    replicaId: string,
    seenSeq: bigint | undefined,
    consumedSeq: bigint,
  ): Promise<void> {
    if (consumedSeq < 0n || (seenSeq !== undefined && seenSeq < 0n)) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Replica progress sequences must be non-negative.",
      );
    }
    if (seenSeq !== undefined && consumedSeq >= seenSeq) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Replica consumed sequence cannot include the current mutation.",
      );
    }
    const replica = await this.replica(identity, replicaId);
    if (replica === null && seenSeq === undefined) return;
    // The replica reported everything through `consumedSeq` settled, and its settlements are
    // reclaimed: a push at or below it is a replay whose identity is gone, and running it again
    // would apply it twice.
    if (seenSeq !== undefined && replica !== null && seenSeq <= replica.consumedSeq) {
      throw new ConvexError({
        code: "EMBEDDED_REPLAY_RECLAIMED",
        message: "Mutation was already settled and reclaimed; its replay cannot run again.",
        consumedSeq: replica.consumedSeq,
      });
    }
    const nextSeen = max(replica?.seenSeq, seenSeq ?? 0n);
    const nextConsumed = max(replica?.consumedSeq, consumedSeq < nextSeen ? consumedSeq : nextSeen);
    if (replica === null) {
      await this.ctx.db.insert("replicas", {
        ...(identity === undefined ? {} : { identity }),
        replicaId,
        seenSeq: nextSeen,
        consumedSeq: nextConsumed,
      });
    } else if (replica.seenSeq !== nextSeen || replica.consumedSeq !== nextConsumed) {
      await this.ctx.db.patch("replicas", replica._id, {
        seenSeq: nextSeen,
        consumedSeq: nextConsumed,
      });
    }
    // Reclaim a slice of what the replica has consumed, on every progress, so a consumed jump
    // past one slice is reclaimed over the pushes after it. A settlement carries the rows its run
    // wrote, so the slice also stops once it has read `PRUNE_BYTES` of the push's transaction, a
    // mutation at a time, and a mutation goes only once its tokens have.
    const meter = new Meter(this.ctx);
    const start = (await meter.residual()).bytesRead;
    for (let pruned = 0; pruned < PRUNE_SLICE; pruned += 1) {
      if (start - (await meter.residual()).bytesRead >= PRUNE_BYTES || (await meter.spent()))
        return;
      const mutation = await this.ctx.db
        .query("mutations")
        .withIndex("by_identity_and_replica_and_commitseq", (q) =>
          q.eq("identity", identity).eq("replicaId", replicaId).lte("commitSeq", nextConsumed),
        )
        .first();
      if (mutation === null) return;
      // A consumed mutation's request has ended, and Convex never reuses a request's id, so no
      // later push can name its token.
      const tokens = await this.ctx.db
        .query("replays")
        .withIndex("by_replicaid_and_mutationid", (q) =>
          q.eq("replicaId", replicaId).eq("mutationId", mutation.mutationId),
        )
        .take(PRUNE_SLICE);
      for (const token of tokens) await this.ctx.db.delete("replays", token._id);
      if (tokens.length === PRUNE_SLICE) return;
      await this.ctx.db.delete("mutations", mutation._id);
    }
  }
}

const max = (left: bigint | undefined, right: bigint): bigint =>
  left === undefined || right > left ? right : left;
