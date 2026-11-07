import { type Infer, v } from "convex/values";

import { revisionValidator } from "../contract/revision";
import { answerValidator, epochValidator } from "../component/sequenced/answers";
import type { Envelope } from "../component/sequenced/claim";
import { cutValidator } from "../component/sequenced/cut";
import { readValidator } from "../component/meter";
import { changeValidator } from "../component/model";
import { namedValidator } from "../component/sequenced/lineage";
import { tailValidator } from "../component/sequenced/tail";
import { carriedValidator } from "../component/uploads";
import type { Replayed as Files } from "../../../../docs/spec/files/storage.yaml";
import type { Claim } from "../../../../docs/spec/mutations/admission.yaml";
import type { Run } from "../../../../docs/spec/mutations/replay.yaml";
import type { Carried, Forward as ForwardLaw } from "../../../../docs/spec/sync/push.yaml";
import type { Written } from "../../../../docs/spec/fields/log.yaml";
import type { Join as JoinLaw } from "../../../../docs/spec/mutations/nested.yaml";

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

/** One revision checkpoint a device's run made, in run order ({@link JoinLaw}). */
export const checkpointValidator = v.union(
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
);
export type Checkpoint = Infer<typeof checkpointValidator>;

/** {@link Written} */
export const pushedFieldValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  row: v.bytes(),
  digest: v.string(),
  cap: v.optional(v.string()),
  upTo: v.optional(v.int64()),
});
export type PushedField = Infer<typeof pushedFieldValidator>;

/** {@link Run}, {@link Files} */
export const pushedValidator = v.object({
  functionName: v.string(),
  args: v.any(),
  counter: v.number(),
  clock: v.number(),
  minted: v.number(),
  fields: v.array(pushedFieldValidator),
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
  oversize: v.optional(v.number()),
  /**
   * Set on a record a call carrying it alone the deployment failed untyped: why, as Convex
   * answered its device. It travels as the same stub and is refused `EMBEDDED_REJECTED` with that
   * reason, as Convex's client rejects a mutation its deployment failed, which spends its counter
   * so the records behind it run.
   */
  failed: v.optional(v.string()),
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
  epoch: epochValidator,
  partition: v.optional(v.string()),
  replicaId: v.string(),
  replicaRoot: v.string(),
  runtime: runtimeRequestValidator,
  acked: v.number(),
  records: v.array(pushedValidator),
});
export type Batch = Infer<typeof batchValidator>;

/** A record's answer: its settlement or refusal, and the rows it wrote as the deployment holds them. */
export const recordAnswerValidator = v.object({
  ...answerValidator.fields,
  rows: v.array(changeValidator),
});
export type RecordAnswer = Infer<typeof recordAnswerValidator>;

const rowValidator = v.object({ table: v.string(), rowId: v.string() });

const leftValidator = {
  written: v.array(rowValidator),
  tails: v.array(v.object({ field: v.string(), tail: tailValidator })),
  woken: v.array(v.string()),
  born: v.array(v.object({ field: v.string(), kind: v.any() })),
  named: v.array(namedValidator),
  numbers: v.array(v.object({ table: v.string(), number: v.number() })),
  unmetered: readValidator,
};

export const replayedValidator = v.object({ ...recordAnswerValidator.fields, ...leftValidator });
export type Replayed = Infer<typeof replayedValidator>;

/** {@link Carried} */
export const batchAnswerValidator = v.object({
  answers: v.array(recordAnswerValidator),
  room: v.number(),
});
export type BatchAnswer = Infer<typeof batchAnswerValidator>;

/** What a device's record of a replicated mutation carries to the mutation's transport. */
export const replayValidator = v.object({
  deployment: v.string(),
  replicaId: v.string(),
  replicaRoot: v.string(),
  contractId: v.string(),
  epoch: epochValidator,
  acked: v.number(),
  seq: v.number(),
  pushed: pushedValidator.omit("args"),
  written: leftValidator.written,
  tails: leftValidator.tails,
  woken: leftValidator.woken,
  named: leftValidator.named,
  numbers: leftValidator.numbers,
  unmetered: readValidator,
});
export type Replay = Infer<typeof replayValidator>;

/** {@link JoinLaw} */
export const viewedValidator = v.object({
  field: v.string(),
  started: v.boolean(),
  cuts: v.array(cutValidator),
  through: v.optional(v.array(cutValidator)),
  below: v.boolean(),
});
export type Viewed = Infer<typeof viewedValidator>;

/**
 * How far a joined run has gone: the order its rows and values were first written in, and how many
 * rows it inserted, functions it scheduled, upload URLs it made, files it stored, revisions it
 * named, checkpoints it took and times it handed its join values.
 */
export const countersValidator = v.object({
  order: v.number(),
  inserts: v.number(),
  schedules: v.number(),
  uploads: v.number(),
  files: v.number(),
  named: v.number(),
  checkpoint: v.number(),
  flushes: v.number(),
});
export type Counters = Infer<typeof countersValidator>;

/** {@link JoinLaw} */
export const joinFieldValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  ref: v.string(),
  after: v.bytes(),
  row: v.optional(v.bytes()),
  tail: v.optional(tailValidator),
  ranged: v.boolean(),
});

/** What a nested call of a device's record reads of its replay ({@link JoinLaw}). */
export const joinReplayValidator = v.object({
  counter: v.number(),
  fields: v.array(joinFieldValidator),
  mutationTime: v.number(),
  randomSeed: v.string(),
  files: v.array(v.union(carriedValidator, v.null())),
  checkpoints: v.array(checkpointValidator),
});
export type JoinReplay = Infer<typeof joinReplayValidator>;

/**
 * What a replicated mutation's nested call of another carries to the callee's transport: its
 * caller's join once a flush made one (`component/joins.ts`), how far its caller has gone, a
 * device's record's replay, and the state the nested call's generator starts from, the caller's
 * next draw.
 */
export const joinValidator = v.object({
  id: v.optional(v.string()),
  counters: countersValidator,
  replay: v.optional(joinReplayValidator),
  entropy: v.optional(v.number()),
  unmetered: readValidator,
  viewed: v.array(viewedValidator),
});
export type Join = Infer<typeof joinValidator>;

/**
 * A nested call's answer to the run it joined: the join once a flush made one, how far the run
 * counted once it returned, its handler's value, and the refusal of that value by the call's
 * return validator.
 */
export const joinedValidator = v.object({
  id: v.optional(v.string()),
  embeddedJoined: countersValidator,
  tails: v.array(v.object({ field: v.string(), tail: tailValidator })),
  viewed: v.array(viewedValidator),
  adopted: v.array(
    v.object({ table: v.string(), rowId: v.string(), field: v.string(), ref: v.string() }),
  ),
  unmetered: readValidator,
  value: v.any(),
  refused: v.optional(v.string()),
});
export type Joined = Infer<typeof joinedValidator>;

/** {@link ForwardLaw} */
export const forwardValidator = v.object({});

export const forwardedValidator = v.object({ value: v.any() });
export type Forwarded = Infer<typeof forwardedValidator>;

/** {@link ForwardLaw} */
export const mutationTransportValidator = v.union(
  v.object({ replay: replayValidator }),
  v.object({ join: joinValidator }),
  v.object({ forward: forwardValidator }),
);

/** {@link Claim} */
export class Envelopes {
  static of(
    this: void,
    deployment: string,
    replicaId: string,
    contractId: string,
    pushed: Pushed,
  ): Envelope {
    return {
      deployment,
      replicaId,
      mutationId: pushed.counter,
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
