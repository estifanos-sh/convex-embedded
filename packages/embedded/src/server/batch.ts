import { type Infer, v } from "convex/values";

import { Hex } from "../lib/digest";
import {
  admissionRowValidator,
  answerValidator,
  epochValidator,
  errorValidator,
} from "../component/sequenced/answers";
import type { Envelope } from "../component/sequenced/claim";
import { readValidator } from "../component/meter";
import { changeValidator } from "../component/model";
import { namedValidator } from "../component/sequenced/lineage";
import { checkpointValidator, frameValidator } from "../component/viewed";
import { tailValidator } from "../component/sequenced/tail";
import { pushedValidator as loggingValidator, tailsValidator } from "../component/pushed";
import { carriedValidator } from "../component/carried";
import { pairValidator, versionValidator } from "../component/chunked/version";
import type { Replayed as Files } from "../../../../docs/spec/files/storage.yaml";
import type { Carried as CarriedLaw, Claim } from "../../../../docs/spec/mutations/admission.yaml";
import type { Held, Run, Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type {
  Answered,
  Carried,
  Forward as ForwardLaw,
  Sent,
} from "../../../../docs/spec/sync/push.yaml";
import type { Holding, Lowered, Unlanded, Written } from "../../../../docs/spec/fields/log.yaml";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Framed, Seated as SeatedLaw } from "../../../../docs/spec/mutations/nested.yaml";
import type { Indexed, Moved, Signed } from "../../../../docs/spec/sync/peers.yaml";
import type { Front } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Room } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/**
 * A runtime identity as every request carries it. The contract id is any string here, so a
 * replica built against another contract reaches the handler, where `currentRuntime` answers it
 * `EMBEDDED_PROTOCOL_MISMATCH` rather than an untyped argument error.
 */
export const runtimeRequestValidator = () =>
  v.object({
    schemaHash: v.string(),
    moduleGraphHash: v.string(),
    contractId: v.string(),
  });

/** {@link Written}, {@link Lowered} */
export const pushedFieldValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    row: v.bytes(),
    cap: v.optional(v.string()),
    upTo: v.optional(v.int64()),
    argument: v.optional(v.string()),
    expected: v.optional(v.any()),
  });
export type PushedField = Infer<ReturnType<typeof pushedFieldValidator>>;

/** A record's write of a field the device holds as chunks: its rows as minted at send, one a
 * container it changed by its address (root first, then `Fold.addresses` order), the argument
 * it took as its declared whole value and that argument's edit where it differs from the row, and
 * the pair its call keyed against ({@link Unlanded}). */
export const heldFieldValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    field: v.string(),
    counter: v.number(),
    rows: v.array(v.object({ address: v.array(v.string()), row: v.bytes() })),
    argument: v.optional(v.string()),
    edit: v.optional(v.bytes()),
    pair: pairValidator(),
    cap: v.optional(v.string()),
    upTo: v.optional(v.int64()),
    /** The stamp its frame went with, none for a record no session framed. */
    stamp: v.optional(v.number()),
  });
export type HeldField = Infer<ReturnType<typeof heldFieldValidator>>;

/** What a record's handler runs with for a field held as chunks (`heads.ts`, Prepared). */
export const headValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    read: v.any(),
    argument: v.optional(v.string()),
    expected: v.any(),
  });

/** A run's record's held field: `read` absent where the run's record before it named the field,
 * whose `expected` it reads ({@link Runs}). */
const ranHeadValidator = () => v.object({ ...headValidator().fields, read: v.optional(v.any()) });

/** What a record's handler left of a field held as chunks, absent when that is its `expected`. */
export const wroteValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    written: v.optional(v.any()),
  });
export type Wrote = Infer<ReturnType<typeof wroteValidator>>;

/** A call's writer of its held rows, the markers its fence made durable, the writers of the
 * placed records the device holds under no dictionary index (its chunks name them,
 * {@link Indexed}), and whether its check reads every chunk. */
export const heldCallValidator = () =>
  v.object({
    writer: v.string(),
    forget: v.array(v.string()),
    members: v.array(v.string()),
    whole: v.boolean(),
    /** The commit timestamp of the writer's last answered call (`MutationResponse.ts`). */
    after: v.optional(v.int64()),
  });
export type HeldCall = Infer<ReturnType<typeof heldCallValidator>>;

export type { HeldAnswer } from "../component/sequenced/answers";

/** {@link Run}, {@link Files}, {@link Signed}, {@link Answered} */
export const pushedValidator = () =>
  v.object({
    functionName: v.string(),
    args: v.any(),
    counter: v.number(),
    clock: v.number(),
    minted: v.number(),
    fields: v.array(pushedFieldValidator()),
    held: v.optional(v.array(heldFieldValidator())),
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
    files: v.array(
      v.object({ ordinal: v.number(), storageId: v.string(), frame: frameValidator() }),
    ),
    revisionCheckpoints: v.array(checkpointValidator()),
    oversize: v.optional(v.number()),
    /** The author's session chain through the record's frame. */
    chain: v.optional(v.bytes()),
    /** The eight-byte digest of each row it wrote as its device holds it. */
    rows: v.optional(v.bytes()),
    /**
     * Set on a record a call carrying it alone the deployment failed untyped: why, as Convex
     * answered its device. It travels as the same stub and is refused `EMBEDDED_REJECTED` with that
     * reason, as Convex's client rejects a mutation its deployment failed, which spends its counter
     * so the records behind it run.
     */
    failed: v.optional(v.string()),
  });
export type Pushed = Infer<ReturnType<typeof pushedValidator>>;

/**
 * A record as its device sends it ({@link Sent}): a list it holds nothing in is absent, an insert's
 * ordinal is its place, its schedules and uploads are counts, and its logical fingerprint is the
 * fingerprint's first eight bytes.
 */
export const sentValidator = () =>
  v.object({
    ...pushedValidator().omit("inserts", "schedules", "uploads").fields,
    fields: v.optional(pushedValidator().fields.fields),
    logicalFingerprint: v.bytes(),
    inserts: v.optional(v.array(v.object({ table: v.string(), localId: v.optional(v.string()) }))),
    schedules: v.optional(v.number()),
    uploads: v.optional(v.number()),
    files: v.optional(pushedValidator().fields.files),
    revisionCheckpoints: v.optional(pushedValidator().fields.revisionCheckpoints),
  });
export type SentRecord = Infer<ReturnType<typeof sentValidator>>;

/** {@link Sent}: the record `sent` spells, every list it left absent empty. */
export function decodeSent(sent: SentRecord): Pushed {
  const ordinals = (count: number | undefined) =>
    Array.from({ length: count ?? 0 }, (_, ordinal) => ({ ordinal }));
  return {
    ...sent,
    fields: sent.fields ?? [],
    logicalFingerprint: Hex.encode(sent.logicalFingerprint),
    inserts: (sent.inserts ?? []).map((insert, ordinal) => ({ ordinal, ...insert })),
    schedules: ordinals(sent.schedules),
    uploads: ordinals(sent.uploads),
    files: sent.files ?? [],
    revisionCheckpoints: sent.revisionCheckpoints ?? [],
  };
}

/**
 * A device's batch: its replica and the root that replica was first minted as, which a reclaim's
 * fresh replica keeps and every id prefix it inserts under belongs to, the newest counter whose
 * answer it holds, and its records; a device pushing another replica of its own principal's
 * records marks its batch `carried` ({@link CarriedLaw}); one carrying push 0 of a writer its
 * rotation moved records to states the retired writer's push it took over ({@link Moved}).
 */
const batchValidator = () =>
  v.object({
    kind: v.literal("batch"),
    deployment: v.string(),
    epoch: epochValidator(),
    partition: v.optional(v.string()),
    replicaId: v.string(),
    replicaRoot: v.string(),
    runtime: runtimeRequestValidator(),
    acked: v.number(),
    /** {@link Front}: one less than the least stamp among the device's frames not yet admitted,
     * its clock when none is; absent for a store with no session, or a carried batch. */
    low: v.optional(v.number()),
    /** {@link Moved}: the retired writer's counter this replica's push 0 took over, stated by the
     * batch carrying push 0 of a writer its rotation moved records to. */
    from: v.optional(v.number()),
    held: v.optional(heldCallValidator()),
    records: v.array(pushedValidator()),
    carried: v.optional(v.literal(true)),
    asked: v.optional(v.array(v.object({ counter: v.number(), seed: v.string() }))),
  });
export type Batch = Infer<ReturnType<typeof batchValidator>>;

/** A batch as its device sends it, each record a {@link sentValidator}. */
export const sentBatchValidator = () =>
  v.object({
    ...batchValidator().fields,
    records: v.array(sentValidator()),
  });
export type SentBatch = Infer<ReturnType<typeof sentBatchValidator>>;

/** A record's answer: its settlement or refusal, and the rows it wrote as the deployment holds them. */
export const recordAnswerValidator = () =>
  v.object({
    ...answerValidator().fields,
    rows: v.array(changeValidator()),
  });
export type RecordAnswer = Infer<ReturnType<typeof recordAnswerValidator>>;

const rowValidator = () => v.object({ table: v.string(), rowId: v.string() });

const leftValidator = () => ({
  written: v.array(rowValidator()),
  tails: v.array(v.object({ field: v.string(), tail: tailValidator() })),
  woken: v.array(v.object({ field: v.string(), job: v.string() })),
  born: v.array(v.object({ field: v.string(), kind: v.any() })),
  named: v.array(namedValidator()),
  numbers: v.array(v.object({ table: v.string(), number: v.number() })),
  unmetered: readValidator(),
});

/**
 * {@link Held}: the replica's admission row as a push call holds it and hands it to each settle,
 * the component's id of it a string here.
 */
const heldValidator = () =>
  v.union(v.null(), v.object({ ...admissionRowValidator().fields, _id: v.string() }));
export type HeldAdmission = Infer<ReturnType<typeof heldValidator>>;

const replayedValidator = () =>
  v.object({
    ...recordAnswerValidator().fields,
    ...leftValidator(),
    heads: v.optional(v.array(wroteValidator())),
    contexts: v.number(),
    admission: heldValidator(),
  });
export type Replayed = Infer<ReturnType<typeof replayedValidator>>;

const deferredValidator = () =>
  v.object({
    deferred: v.object({
      push: v.object({ ...loggingValidator().fields, tails: tailsValidator() }),
      woken: leftValidator().woken,
      kinds: v.array(v.object({ field: v.string(), kind: v.any() })),
      fresh: v.array(v.object({ field: v.string(), tail: tailValidator() })),
    }),
    rows: v.array(changeValidator()),
    written: leftValidator().written,
    named: leftValidator().named,
    numbers: leftValidator().numbers,
    unmetered: readValidator(),
    heads: v.optional(v.array(wroteValidator())),
    contexts: v.number(),
  });
export type Pending = Infer<ReturnType<typeof deferredValidator>>;

const preparedValidator = () =>
  v.object({
    rows: v.array(v.object({ table: v.string(), rowId: v.string(), row: v.any() })),
    seen: v.array(v.object({ field: v.string(), view: v.any() })),
    behind: v.boolean(),
    defers: v.boolean(),
    from: v.optional(v.array(v.object({ field: v.string(), value: v.optional(v.any()) }))),
  });

/** A held field's chunks as `embedded:pull` answers them once its control started. */
export const startedValidator = () =>
  v.object({
    kind: v.literal("started"),
    control: versionValidator(),
    row: v.object({ version: v.optional(versionValidator()), digest: v.string() }),
    router: v.bytes(),
    directory: v.optional(v.bytes()),
    nested: v.array(
      v.object({
        address: v.array(v.string()),
        router: v.bytes(),
        directory: v.optional(v.bytes()),
      }),
    ),
    chunks: v.array(v.object({ inc: v.number(), chunk: v.bytes() })),
    maps: v.array(v.bytes()),
    own: v.optional(v.number()),
    status: v.union(v.null(), v.object({ counter: v.number(), through: v.optional(v.number()) })),
    raw: v.optional(v.any()),
  });

/** A held field the call folded in its write, and its chunks at the call's commit
 * ({@link Holding}). */
export const landedValidator = () => v.object({ field: v.string(), chunks: startedValidator() });
export type Landed = Infer<ReturnType<typeof landedValidator>>;

/** {@link Carried} */
export const batchAnswerValidator = () =>
  v.object({
    answers: v.array(recordAnswerValidator()),
    room: v.number(),
    chunks: v.optional(v.array(landedValidator())),
  });
export type BatchAnswer = Infer<ReturnType<typeof batchAnswerValidator>>;

/**
 * What a device's record of a replicated mutation carries to the mutation's transport, the key of
 * its pusher's principal among it, which the push call resolved once ({@link Principal}).
 */
export const replayValidator = () =>
  v.object({
    deployment: v.string(),
    replicaId: v.string(),
    replicaRoot: v.string(),
    identity: v.optional(v.string()),
    contractId: v.string(),
    epoch: epochValidator(),
    acked: v.number(),
    low: v.optional(v.number()),
    from: v.optional(v.number()),
    seq: v.number(),
    pushed: pushedValidator().omit("args"),
    written: leftValidator().written,
    tails: leftValidator().tails,
    woken: leftValidator().woken,
    named: leftValidator().named,
    numbers: leftValidator().numbers,
    unmetered: readValidator(),
    room: v.optional(v.number()),
    run: v.optional(preparedValidator()),
    heads: v.optional(v.array(headValidator())),
    /** {@link CarriedLaw}: the record was pushed by another device than its author's. */
    carried: v.optional(v.literal(true)),
    admission: heldValidator(),
  });
export type Replay = Infer<ReturnType<typeof replayValidator>>;

/**
 * A record's replay as its run reads it: the rows its call's earlier records wrote, by
 * `table\u0000rowId`, and the job each field they woke runs ({@link Runs}). A shared run holds
 * one of each for all its records and adds to them as each returns.
 */
export type Replaying = Omit<Replay, "written" | "woken"> & {
  readonly written: ReadonlySet<string>;
  readonly woken: ReadonlyMap<string, string>;
};

const usageValidator = () =>
  v.object({
    documentsRead: v.optional(v.number()),
    bytesRead: v.optional(v.number()),
    databaseQueries: v.optional(v.number()),
    documentsWritten: v.optional(v.number()),
    bytesWritten: v.optional(v.number()),
    functionsScheduled: v.optional(v.number()),
    scheduledFunctionArgsBytes: v.optional(v.number()),
    filesWritten: v.optional(v.number()),
    fileWriteBytes: v.optional(v.number()),
    filesRead: v.optional(v.number()),
    fileReadBytes: v.optional(v.number()),
  });

/** {@link Runs}; `first`, a run that begins its call, runs its first record past the room ({@link Room}). */
const runValidator = () =>
  v.object({
    ...replayValidator().omit("seq", "pushed", "run", "heads").fields,
    first: v.optional(v.literal(true)),
    bytes: v.number(),
    rows: preparedValidator().fields.rows,
    chain: preparedValidator().fields.from,
    records: v.array(
      v.object({
        functionName: v.string(),
        args: v.any(),
        seq: v.number(),
        pushed: pushedValidator().omit("args"),
        need: usageValidator(),
        rows: usageValidator(),
        seen: preparedValidator().fields.seen,
        heads: v.optional(v.array(ranHeadValidator())),
      }),
    ),
  });
export type RunRequest = Infer<ReturnType<typeof runValidator>>;

const ranValidator = () =>
  v.object({
    answers: v.array(replayedValidator()),
    contexts: v.number(),
    ended: v.optional(v.object({ at: v.number(), why: v.string() })),
    refused: v.optional(
      v.object({ at: v.number(), error: errorValidator(), limit: v.optional(v.string()) }),
    ),
  });
export type Ran = Infer<ReturnType<typeof ranValidator>>;

/**
 * How far a joined run has gone: the order its rows and values were first written in, and how many
 * rows it inserted, in all and of each table, functions it scheduled, upload URLs it made, files it
 * stored and revisions it named, and the nested calls the whole tree opened.
 */
export const countersValidator = () =>
  v.object({
    order: v.number(),
    inserts: v.number(),
    schedules: v.number(),
    uploads: v.number(),
    files: v.number(),
    named: v.number(),
    tables: v.record(v.string(), v.number()),
    contexts: v.number(),
  });
export type Counters = Infer<ReturnType<typeof countersValidator>>;

/**
 * A file a device's run stored, by its ordinal among the files the run stored: what the replica's
 * upload bound, or `null` where none did.
 */
export const filedValidator = () =>
  v.object({
    ordinal: v.number(),
    frame: frameValidator(),
    file: v.union(carriedValidator(), v.null()),
  });
export type Filed = Infer<ReturnType<typeof filedValidator>>;

/**
 * What a nested call of a device's record reads of its replay ({@link SeatedLaw}): of its files and
 * the revision checkpoints no call has taken, those the call and its own calls made ({@link Framed}).
 */
export const joinReplayValidator = () =>
  v.object({
    counter: v.number(),
    mutationTime: v.number(),
    randomSeed: v.string(),
    files: v.array(filedValidator()),
    checkpoints: v.array(checkpointValidator()),
  });
export type JoinReplay = Infer<ReturnType<typeof joinReplayValidator>>;

/**
 * What a replicated mutation's nested call of another carries to the callee's transport: how far
 * its caller has gone, a device's record's replay, the state the nested call's generator starts
 * from, the caller's next draw, and the contexts its push handed the record.
 */
export const joinValidator = () =>
  v.object({
    counters: countersValidator(),
    replay: v.optional(joinReplayValidator()),
    entropy: v.optional(v.number()),
    unmetered: readValidator(),
    room: v.optional(v.number()),
    named: v.array(namedValidator()),
    /** The table numbers the caller learned, so the callee's reads of an id find its table at once. */
    numbers: leftValidator().numbers,
    /** {@link CarriedLaw}: the joined run's record was pushed by another device than its author's. */
    carried: v.optional(v.literal(true)),
  });
export type Join = Infer<ReturnType<typeof joinValidator>>;

/**
 * A row a run wrote: whether it inserted it (and its insert's ordinal), deleted it, and wrote it
 * plainly.
 */
export const touchedValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    inserted: v.boolean(),
    deleted: v.optional(v.literal(true)),
    plain: v.boolean(),
    order: v.number(),
    insert: v.optional(v.number()),
  });
export type Touched = Infer<ReturnType<typeof touchedValidator>>;

/** A function scheduled, an upload URL made, or a revision named for a checkpoint, by ordinal. */
export const effectValidator = () =>
  v.object({
    kind: v.union(v.literal("schedule"), v.literal("upload"), v.literal("named")),
    ordinal: v.number(),
    id: v.string(),
    checkpoint: v.optional(v.number()),
  });

/**
 * A nested call's answer to the run it joined ({@link SeatedLaw}): how far the run counted once it
 * returned, the rows it and its own calls wrote, each collaborative field they wrote, which its row
 * holds, the value each held before the first of them seated it, their effects and the checkpoints
 * they took, its handler's value, and the refusal of that value by the call's return validator.
 */
const joinedValidator = () =>
  v.object({
    embeddedJoined: countersValidator(),
    named: v.array(namedValidator()),
    rows: v.array(touchedValidator()),
    fields: v.array(
      v.object({ table: v.string(), rowId: v.string(), field: v.string(), order: v.number() }),
    ),
    held: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        field: v.string(),
        value: v.optional(v.any()),
      }),
    ),
    effects: v.array(effectValidator()),
    taken: v.array(v.number()),
    unmetered: readValidator(),
    value: v.any(),
    refused: v.optional(v.string()),
  });
export type Joined = Infer<ReturnType<typeof joinedValidator>>;

/** {@link ForwardLaw} */
export const forwardValidator = () => v.object({});

export const forwardedValidator = () => v.object({ value: v.any() });
export type Forwarded = Infer<ReturnType<typeof forwardedValidator>>;

/** {@link ForwardLaw} */
export const mutationTransportValidator = () =>
  v.union(
    v.object({ replay: replayValidator() }),
    v.object({ join: joinValidator() }),
    v.object({ forward: forwardValidator() }),
  );

/** {@link Claim} */
export class Envelopes {
  /** {@link Front}: the least stamp the record's held fields went with, none unframed. */
  static stamped(this: void, held: readonly HeldField[]): { stamp?: number } {
    let stamp = Number.MAX_SAFE_INTEGER;
    for (const field of held)
      if (field.stamp !== undefined && field.stamp > 0) stamp = Math.min(stamp, field.stamp);
    return stamp < Number.MAX_SAFE_INTEGER ? { stamp } : {};
  }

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
