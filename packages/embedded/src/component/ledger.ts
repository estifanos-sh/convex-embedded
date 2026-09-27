import { ConvexError, type Infer } from "convex/values";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import type { settlementValidator } from "./model";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { hostedError } from "../lib/error";
import { WIRE_REPLAY_WINDOW_MS } from "../contract/generated";
import { read as readTime } from "./time";

type Settlement = Infer<typeof settlementValidator>;
type Mutation = Doc<"mutations">;
type Replay = Doc<"replays">;

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs this module in the browser.
const REPLAY_SWEEP = Reference.make<typeof internal.protocol.replaySweep>("protocol:replaySweep");

const MAX_SETTLEMENT_PRUNE = 64;
const REPLAY_SWEEP_SLICE = 256;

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
 * has seen and consumed, and the requests the pushes arrived on. A settled mutation is held until
 * its replica reports it consumed; a request's row is held for its replay window.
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
      expiresAt: readTime() + WIRE_REPLAY_WINDOW_MS,
    });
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
    // Every local commit takes a sequence, replicated or not, so the window is counted in the
    // settlements the replica retains, not measured along its sequence.
    if (seenSeq !== undefined) {
      const retained = await this.ctx.db
        .query("mutations")
        .withIndex("by_identity_and_replica_and_commitseq", (q) =>
          q.eq("identity", identity).eq("replicaId", replicaId).gt("commitSeq", nextConsumed),
        )
        .take(MAX_SETTLEMENT_PRUNE);
      if (retained.length >= MAX_SETTLEMENT_PRUNE) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "Replica progress exceeds the supported in-flight window.",
        );
      }
    }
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
    if (nextConsumed <= (replica?.consumedSeq ?? 0n)) return;
    // Reclaim what the replica has consumed, up to one in-flight window of settlements.
    const consumed = await this.ctx.db
      .query("mutations")
      .withIndex("by_identity_and_replica_and_commitseq", (q) =>
        q.eq("identity", identity).eq("replicaId", replicaId).lte("commitSeq", nextConsumed),
      )
      .take(MAX_SETTLEMENT_PRUNE);
    for (const mutation of consumed) await this.ctx.db.delete("mutations", mutation._id);
  }

  /**
   * Retire request rows past their window, a slice at a time, off the push path. While a slice
   * leaves more behind, the sweep reschedules itself as a pass and holds the marker, so the cron
   * starts no second chain beside it: the sweep keeps up with whatever rate rows lapse at.
   */
  async sweep(this: Ledger<MutationCtx>, pass: boolean): Promise<void> {
    const marker = await this.ctx.db
      .query("sweeps")
      .withIndex("by_name", (q) => q.eq("name", "replays"))
      .first();
    if ((marker !== null) !== pass) return;
    const expired = await this.ctx.db
      .query("replays")
      .withIndex("by_expiresat", (q) => q.lt("expiresAt", readTime()))
      .take(REPLAY_SWEEP_SLICE + 1);
    for (const replay of expired.slice(0, REPLAY_SWEEP_SLICE)) {
      await this.ctx.db.delete("replays", replay._id);
    }
    if (expired.length > REPLAY_SWEEP_SLICE) {
      if (marker === null) await this.ctx.db.insert("sweeps", { name: "replays" });
      await this.ctx.scheduler.runAfter(0, REPLAY_SWEEP, { pass: true });
    } else if (marker !== null) {
      await this.ctx.db.delete("sweeps", marker._id);
    }
  }
}

const max = (left: bigint | undefined, right: bigint): bigint =>
  left === undefined || right > left ? right : left;
