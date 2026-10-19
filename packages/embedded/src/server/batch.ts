import { type Infer, v } from "convex/values";

import { answerValidator } from "../component/sequenced/answers";
import type { Envelope } from "../component/sequenced/claim";
import { pinAnswerValidator, pinValidator } from "../component/sequenced/pins";
import { basesValidator, readValidator } from "../component/sequenced/reads";
import { revisionValidator } from "../contract/revision";
import { changeValidator } from "../component/model";

/**
 * A runtime identity as every request carries it. The contract id is any string here, so a
 * replica built against another contract reaches the handler, where `currentRuntime` answers it
 * `EMBEDDED_PROTOCOL_MISMATCH` rather than an untyped argument error.
 */
export const runtimeRequestValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.string(),
});

/**
 * One record of a device's batch (docs/laws/settlement.md): the replicated mutation its device ran
 * and its arguments (hosted ids), the record's bytes (its counter, its first clock and each
 * collaborative field it wrote, by `fieldRef`, with the seq it stood on and its edits), and what
 * the run did besides that the deployment's run must match or answer.
 */
export const pushedValidator = v.object({
  functionName: v.string(),
  args: v.any(),
  record: v.bytes(),
  logicalFingerprint: v.string(),
  idPaths: v.optional(v.any()),
  mutationTime: v.number(),
  randomSeed: v.string(),
  /** The rows it inserted, in order, each with the id the device minted for it. */
  inserts: v.array(
    v.object({ ordinal: v.number(), table: v.string(), localId: v.optional(v.string()) }),
  ),
  /** One ordinal a function it scheduled, and an upload URL it made. */
  schedules: v.array(v.object({ ordinal: v.number() })),
  uploads: v.array(v.object({ ordinal: v.number() })),
  revisionCheckpoints: v.array(
    v.union(
      v.object({
        ordinal: v.number(),
        operation: v.union(v.literal("create"), v.literal("retain")),
        table: v.string(),
        rowId: v.string(),
      }),
      // A restore of a refused write carries the revision its device restored: the deployment
      // never holds a write it denied.
      v.object({
        ordinal: v.number(),
        operation: v.literal("restore"),
        table: v.string(),
        rowId: v.string(),
        revision: revisionValidator,
      }),
    ),
  ),
  /** The rows whose collaborative fields its run read or wrote, by hosted id. */
  reads: v.array(v.object({ table: v.string(), rowId: v.string() })),
  /**
   * Set on a record whose entry would put its call past Convex's bound on a function's arguments
   * (`functionArgumentBytes`): what Convex measures a call carrying the entry alone at. It travels
   * as a stub (its record's counter and first clock, no field, no arguments or effects) and is
   * refused `limitExceeded`, which spends its counter so the records behind it run.
   */
  oversize: v.optional(v.number()),
  /**
   * The seq each collaborative field its run read or wrote stood at, by `fieldRef`: every field of
   * each row its run read, as a mutation builds them all, and each field it wrote blindly. The
   * deployment reads these from immutable documents; a field its own run reads that the device's
   * did not stands at its head, which a sequencer batch may move under the push.
   */
  bases: basesValidator,
});
export type Pushed = Infer<typeof pushedValidator>;

/**
 * A device's batch: its replica and the root that replica was first minted as, which a reclaim's
 * fresh replica keeps and every id prefix it inserts under belongs to, the newest counter whose
 * answer it holds, and its records.
 */
export const batchValidator = v.object({
  kind: v.literal("batch"),
  deployment: v.string(),
  replicaId: v.string(),
  replicaRoot: v.string(),
  runtime: runtimeRequestValidator,
  acked: v.number(),
  /**
   * The replica's merged records still pending before this batch: what each field's `B` folds
   * on, with the batch's records before each record's own.
   */
  pending: v.array(v.number()),
  /**
   * The replica's pins it holds no longer as the deployment holds them, per field its device holds
   * (`component/sequenced/pins.ts`): the lowest base among its unresolved records of the field, or
   * the seq it holds the field at when it has none; a field it no longer holds, released.
   */
  pins: v.array(pinValidator),
  records: v.array(pushedValidator),
});
export type Batch = Infer<typeof batchValidator>;

/** A record's answer: its settlement or refusal, and the rows it wrote as the deployment holds them. */
export const recordAnswerValidator = v.object({
  ...answerValidator.fields,
  rows: v.array(changeValidator),
});
export type RecordAnswer = Infer<typeof recordAnswerValidator>;

/**
 * A batch's answer: each record it ran, in order, and each of its pins it took up, in order,
 * taken or refused (`pinAnswerValidator`); the device carries the pins past those again.
 */
export const batchAnswerValidator = v.object({
  answers: v.array(recordAnswerValidator),
  pinned: v.array(pinAnswerValidator),
});
export type BatchAnswer = Infer<typeof batchAnswerValidator>;

/** What a replicated mutation's replay carries under its reserved argument. */
export const replayValidator = v.object({
  deployment: v.string(),
  replicaId: v.string(),
  replicaRoot: v.string(),
  contractId: v.string(),
  acked: v.number(),
  /** The record as its device pushed it, but its arguments, which the call itself carries. */
  pushed: pushedValidator.omit("args"),
  /** The replica's merged records pending before the batch, which bound its release point. */
  pending: v.array(v.number()),
  /** Whether the record wakes the sequencer: no record before it in the call queued a write. */
  wake: v.boolean(),
  /** Each read row's `B`, as the batch's prepare read it ahead, while it holds. */
  ahead: v.optional(readValidator),
});
export type Replay = Infer<typeof replayValidator>;

/**
 * What a replicated mutation's run has done through its capture so far (`server/run.ts`), which a
 * nested call joining it takes up and answers as it leaves it: the rows it wrote and inserted,
 * each collaborative value it wrote last, the scheduled functions and upload URLs it made, and
 * where its replay's revision checkpoints stand.
 */
export const ledgerValidator = v.object({
  touched: v.array(
    v.object({ table: v.string(), id: v.string(), inserted: v.boolean(), plain: v.boolean() }),
  ),
  inserts: v.array(v.object({ table: v.string(), id: v.string() })),
  initial: v.array(
    v.object({ table: v.string(), rowId: v.string(), field: v.string(), value: v.any() }),
  ),
  merged: v.array(
    v.object({ table: v.string(), id: v.string(), field: v.string(), value: v.any() }),
  ),
  schedules: v.array(v.string()),
  uploads: v.array(v.string()),
  checkpoint: v.number(),
  named: v.array(v.object({ ordinal: v.number(), revId: v.string() })),
});
export type Ledger = Infer<typeof ledgerValidator>;

/**
 * What a replicated mutation's nested call of another carries under its reserved argument: the
 * join its caller's transaction holds, the caller's replay, the state the nested call's generator
 * starts from (the caller's next draw), and the caller's ledger.
 */
export const joinValidator = v.object({
  id: v.string(),
  replay: v.optional(replayValidator),
  entropy: v.optional(v.number()),
  ledger: ledgerValidator,
});
export type Join = Infer<typeof joinValidator>;

/**
 * What a record's claim names (docs/laws/admission.md, Claim): the mutation, as the record (its
 * `counter`) and its envelope carry it. A resend of one counter with any of it changed is another
 * claim.
 */
export class Envelopes {
  static of(
    this: void,
    deployment: string,
    replicaId: string,
    contractId: string,
    pushed: Pushed,
    counter: number,
  ): Envelope {
    return {
      deployment,
      replicaId,
      mutationId: counter,
      logicalFingerprint: pushed.logicalFingerprint,
      runtime: contractId,
      functionName: pushed.functionName,
      args: pushed.args,
      idPaths: pushed.idPaths ?? null,
      mutationTime: pushed.mutationTime,
      randomSeed: new TextEncoder().encode(pushed.randomSeed).slice().buffer,
      localSchedules: pushed.schedules,
      uploads: pushed.uploads,
      revisionCheckpoints: pushed.revisionCheckpoints,
      inserts: pushed.inserts,
    };
  }
}
