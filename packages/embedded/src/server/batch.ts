import { type Infer, v } from "convex/values";

import { checkpointValidator, countersValidator } from "../component/joins";
import {
  answerValidator,
  basesValidator,
  pinAnswerValidator,
  pinValidator,
  readValidator,
  stoodValidator,
} from "../component/sequenced/answers";
import type { Envelope } from "../component/sequenced/claim";
import { changeValidator } from "../component/model";
import { namedValidator } from "../component/sequenced/lineage";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";
import type { Claim } from "../../../../docs/spec/mutations/admission.yaml";
import type { Run } from "../../../../docs/spec/mutations/replay.yaml";
import type { Pushed } from "../../../../docs/spec/sync/reset.md";
import type { Forward as ForwardLaw } from "../../../../docs/spec/sync/push.yaml";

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
 * One record of a device's batch ({@link Run}): the replicated mutation its device ran
 * and its arguments (hosted ids), the record's bytes (its counter, its first clock and each
 * collaborative field it wrote, by `fieldRef`, with the seq it stood on and its edits), and what
 * the run did besides that the deployment's run must match or answer, its stored files among them
 * ({@link Replayed}).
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
  /**
   * Each file it stored, by the hosted id its upload bound, which the device sends only once the
   * upload completed.
   */
  files: v.array(v.object({ ordinal: v.number(), storageId: v.string() })),
  revisionCheckpoints: v.array(checkpointValidator),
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
   * Set on a record a call carrying it alone the deployment failed untyped: why, as Convex
   * answered its device. It travels as the same stub and is refused `EMBEDDED_REJECTED` with that
   * reason, as Convex's client rejects a mutation its deployment failed, which spends its counter
   * so the records behind it run.
   */
  failed: v.optional(v.string()),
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
 * The epoch of the deployment's state the device's store replicated, which every push that writes
 * names ({@link Pushed}): `null` before any reset.
 */
export const epochValidator = v.union(v.string(), v.null());

/**
 * A device's batch: its replica and the root that replica was first minted as, which a reclaim's
 * fresh replica keeps and every id prefix it inserts under belongs to, the newest counter whose
 * answer it holds, and its records.
 */
export const batchValidator = v.object({
  kind: v.literal("batch"),
  deployment: v.string(),
  epoch: epochValidator,
  partition: v.optional(v.string()),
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

/** A replay's answer to its push: the record's, and whether it queued a write a batch places. */
export const replayedValidator = v.object({ ...recordAnswerValidator.fields, queued: v.boolean() });
export type Replayed = Infer<typeof replayedValidator>;

/**
 * A batch's answer: each record it ran, in order, and each of its pins it took up, in order,
 * taken or refused (`pinAnswerValidator`); the device carries the pins past those again.
 */
export const batchAnswerValidator = v.object({
  answers: v.array(recordAnswerValidator),
  pinned: v.array(pinAnswerValidator),
});
export type BatchAnswer = Infer<typeof batchAnswerValidator>;

/** What a device's record of a replicated mutation carries to the mutation's transport. */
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
  /** The read rows' `B` as the batch's prepare read it ahead, as many as the call holds. */
  ahead: readValidator,
  /**
   * The oldest version each `B` of `ahead` stands on that no record before it in the call read in
   * the transaction, which its settle reads (`Tops.stood`).
   */
  stood: stoodValidator,
  /** The pairs the call found for the minted ids of `ahead` and the arguments, which the run takes. */
  named: v.array(namedValidator),
});
export type Replay = Infer<typeof replayValidator>;

/**
 * What a replicated mutation's nested call of another carries to the callee's transport: the
 * join its caller's transaction holds (`component/joins.ts`), and the state the nested call's
 * generator starts from, the caller's next draw.
 */
export const joinValidator = v.object({ id: v.string(), entropy: v.optional(v.number()) });
export type Join = Infer<typeof joinValidator>;

/**
 * A nested call's answer to the run it joined: how far the join counted once it returned, its
 * handler's value, and the refusal of that value by the call's return validator.
 */
export const joinedValidator = v.object({
  embeddedJoined: countersValidator,
  value: v.any(),
  refused: v.optional(v.string()),
});
export type Joined = Infer<typeof joinedValidator>;

/** {@link ForwardLaw} */
export const forwardValidator = v.object({
  replicaId: v.string(),
  replicaRoot: v.string(),
  shown: v.array(v.string()),
});
export type Forward = Infer<typeof forwardValidator>;

export const forwardedValidator = v.object({
  value: v.any(),
  shown: v.array(v.object({ field: v.string(), seq: v.number(), value: v.any() })),
});
export type Forwarded = Infer<typeof forwardedValidator>;

/**
 * What a replicated mutation's transport takes under `Transport.FIELD`: a device's record to
 * replay, which it answers with a `RecordAnswer`, or a nested call's join, which it answers with a
 * `Joined`; or {@link ForwardLaw}.
 */
export const mutationTransportValidator = v.union(
  v.object({ replay: replayValidator }),
  v.object({ join: joinValidator }),
  v.object({ forward: forwardValidator }),
);

/**
 * What a record's claim names ({@link Claim}): the mutation, as the record (its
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
