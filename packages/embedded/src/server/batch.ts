import { type Infer, v } from "convex/values";

import { Hex } from "../lib/digest";
import { hostedError } from "../lib/error";
import { Minted } from "../lib/minted";
import { Inserts } from "./inserts";
import { Packed } from "./packed";
import { Paged, pagedValidator } from "./paged";
import {
  admissionRowValidator,
  answeredEffectsValidator,
  answerValidator,
  epochValidator,
  errorValidator,
  heldAnswerValidator,
} from "../component/sequenced/answers";
import type { Envelope } from "../component/sequenced/claim";
import { Judged } from "../component/sequenced/judged";
import { Taken } from "../component/sequenced/taken";
import { readValidator } from "../component/meter";
import { changeValidator } from "../component/model";
import type { Same } from "./same";
import { namedValidator } from "../component/sequenced/lineage";
import { checkpointValidator, frameValidator } from "../component/viewed";
import { tailValidator } from "../component/sequenced/tail";
import { pushedValidator as loggingValidator, tailsValidator } from "../component/pushed";
import { carriedValidator } from "../component/carried";
import { roomClaimValidator, roomFrameValidator } from "../component/room";
import { pairValidator, versionValidator } from "../component/chunked/version";
import { nextValidator, statusValidator } from "../component/status";
import type { Replayed as Files } from "../../../../docs/spec/files/storage.yaml";
import type { Carried as CarriedLaw, Claim } from "../../../../docs/spec/mutations/admission.yaml";
import type { Held, Run, Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type { Hosted } from "../../../../docs/spec/sync/status.yaml";
import type {
  Answered,
  Carried,
  Envelope as EnvelopeLaw,
  Forward as ForwardLaw,
  Sent,
} from "../../../../docs/spec/sync/push.yaml";
import type {
  Born,
  Follow,
  Hold,
  Lowered,
  Reads,
  Unlanded,
  Written,
} from "../../../../docs/spec/fields/log.yaml";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Framed, Seated as SeatedLaw } from "../../../../docs/spec/mutations/nested.yaml";
import type {
  Departed,
  Indexed,
  Moved,
  Ranked,
  Signed,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Front } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Room } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Stands } from "./stands";

/**
 * The wire contract id every request carries ({@link EnvelopeLaw}). Any string here, so a replica
 * built against another contract reaches the handler, where `wireContractId` answers it
 * `EMBEDDED_PROTOCOL_MISMATCH` rather than an untyped argument error.
 */
export const contractValidator = () => v.string();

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
    /** {@link Unlanded}: the digest of the value its device seeded a field of a row it inserted
     * from, carried until the device holds the field's log. */
    seed: v.optional(v.string()),
  });
export type PushedField = Infer<ReturnType<typeof pushedFieldValidator>>;

/** A record's write of a field the device holds as chunks: its rows as minted at send, one a
 * container it changed by its address (root first, then `Fold.addresses` order), the argument
 * it took as its declared whole value and that argument's edit where it differs from the row, and
 * the pair its call keyed against ({@link Unlanded}). */
/** A held field by its row and its reference, as a device names one it holds a record of that no
 * fold folded ({@link Carried}). */
export const unfoldedValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), name: v.string(), field: v.string() });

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
    /** The stamp its frame went with, none for a record no session framed. */
    stamp: v.optional(v.number()),
    /** Its call wrote the kind's empty value, a removal among them (fields/log.yaml, Removed). */
    emptied: v.optional(v.literal(true)),
  });
export type HeldField = Infer<ReturnType<typeof heldFieldValidator>>;

/** What a record's handler runs with for a field held as chunks (`heads.ts`, Prepared). */
export const headValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    read: v.optional(v.any()),
    argument: v.optional(v.string()),
    expected: v.optional(v.any()),
    digest: v.string(),
    unminted: v.optional(v.string()),
    /** `expected`'s digest with each id the call found spelled hosted, where that is not `digest`
     * (docs/spec/fields/lineage.yaml, Respelled). */
    spelled: v.optional(v.string()),
    moved: v.optional(v.literal(true)),
    /** The counter of the call's record before it on the field whose `expected` `read` is. */
    after: v.optional(v.number()),
    /** {@link Runs}: `read` is what the run's record before it on the field left, which the call
     * hands the run once. */
    left: v.optional(v.literal(true)),
    born: v.optional(v.literal(true)),
    /** The digest of what the field's row holds, where the call knows it: a seat of it whose row
     * held this before it the run leaves for the call's hold to store over ({@link SeatedLaw}). */
    row: v.optional(v.string()),
    /** The record wrote the kind's empty value, so a handler's removal of the field or write of
     * that value authors its write (fields/log.yaml, Removed). */
    emptied: v.optional(v.literal(true)),
  });

/** A held field a record does not name, as the head on the push's snapshot and the call's records
 * before it left it, which the record's reads of it answer from it on; none where that is the
 * row's value; `named` where a record of the call named it, so every later record reads it,
 * whatever its rows (`heads.ts`, Prepared). */
export const stoodValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    read: v.optional(v.any()),
    named: v.optional(v.literal(true)),
  });
export type Stood = Infer<ReturnType<typeof stoodValidator>>;

/** A seat a run left in its row for the call's hold (`wroteValidator`). */
export const seatValidator = () =>
  v.object({
    digest: v.string(),
    rest: v.number(),
    entries: v.optional(v.any()),
    bytes: v.number(),
  });
export type Seat = Infer<ReturnType<typeof seatValidator>>;

/** What a record's handler left of a field held as chunks, absent when that is its `expected`:
 * `kept` where it left the value it read. */
export const wroteValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    written: v.optional(v.any()),
    /** The handler wrote the items its record added new, `expected`'s unminted form. */
    unminted: v.optional(v.literal(true)),
    /** `written` is what a restore wrote back, the row's value, which stands for the record's ops:
     * they apply as authored over what landed since, `written` never its correction
     * (docs/spec/mutations/revisions.yaml, Patch). */
    restored: v.optional(v.literal(true)),
    kept: v.optional(v.literal(true)),
    /** The handler wrote nothing of the field, so its row holds what it held before, or where
     * `seated`, what the record read of it ({@link SeatedLaw}). */
    unwritten: v.optional(v.literal(true)),
    seated: v.optional(v.literal(true)),
    /** The handler wrote `expected` spelled hosted, by the ids the call found and those its run
     * took or found: the digest of what it wrote, which the call's spelling of `expected` holds
     * to, so the value crosses no call (docs/spec/fields/lineage.yaml, Respelled). */
    respelled: v.optional(v.string()),
    /** The run left its seat of the field, the call's hold storing over it: the digest of the value
     * it left, and its row as the hold patches it, the bytes beside the field's and its version
     * entries, and its whole size, which the hold's patch reads ({@link SeatedLaw}). */
    seat: v.optional(seatValidator()),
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

/**
 * {@link Departed}: a sealed field of a row the record moved to another audience, sealed again by
 * its device to the destination's newest generation: the row, the field, the digest under
 * `Domain.VALUE` of the envelope the run met, and the envelope that replaces it.
 */
export const swapValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    digest: v.bytes(),
    envelope: v.bytes(),
  });
export type Swap = Infer<ReturnType<typeof swapValidator>>;

/** {@link Run}, {@link Files}, {@link Signed}, {@link Answered}, {@link Ranked}, {@link SupersededLaw}, {@link Departed} */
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
    /**
     * The id the device minted for each row it inserted, in order, joined by `,` as it sends them
     * (`i`): each names its row's table (`Inserts.decode`), and an insert crosses each call as its
     * id's bytes.
     */
    inserts: v.string(),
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
    /** {@link Reads}: the rows of tables holding held fields its device's run read. */
    reads: v.optional(v.array(v.object({ table: v.string(), rowId: v.string() }))),
    /** {@link Carried}: each held field of those rows that holds a record of its device no fold
     * folded, which the call's check reads `S` of. */
    unfolded: v.optional(v.array(unfoldedValidator())),
    /**
     * Set on a record a call carrying it alone the deployment failed untyped: why, as Convex
     * answered its device. It travels as the same stub and is refused `EMBEDDED_REJECTED` with that
     * reason, as Convex's client rejects a mutation its deployment failed, which spends its counter
     * so the records behind it run.
     */
    failed: v.optional(v.string()),
    /** {@link Ranked}: its room frames, one a room it wrote rows of. */
    frames: v.optional(v.array(roomFrameValidator())),
    /** {@link SupersededLaw}: the foreign room records it overwrote blindly. */
    claims: v.optional(v.array(roomClaimValidator())),
    /** {@link Departed}: the sealed fields its device sealed again to a moved row's audience. */
    swaps: v.optional(v.array(swapValidator())),
  });
export type Pushed = Infer<ReturnType<typeof pushedValidator>>;

/**
 * A record as its device sends it ({@link Sent}), each key one letter: `n` its function, `a` its
 * arguments, `c` its counter, `k` its clock, `m` the ids it minted (absent for none), `s` its seed,
 * `t` its time, `p` its logical fingerprint's eight bytes then each row's print, `i` the id it
 * minted for each row it inserted, which names the row's table, joined by `,`, `w` its fields' rows
 * and `h` its held fields, each {@link Paged}, a held field's rows too, `d` its id paths, `e` and `u` how many functions it scheduled and upload URLs it made,
 * `f` its files, `q` the rows its run read ({@link Reads}) as one {@link Packed} string, `b` the
 * held fields of those rows that hold a record of its device no fold folded, {@link Paged}, `r` its
 * revision checkpoints, `g` its author's chain, `o` and `x` a
 * stub's size and failure, `y` its room frames, `z` its claims of foreign room records and `j` its
 * sealed fields sealed again to a moved row's audience ({@link Departed}). A list it holds nothing in is absent.
 */
export const sentValidator = () => {
  const pushed = pushedValidator().fields;
  return v.object({
    n: pushed.functionName,
    a: pushed.args,
    c: pushed.counter,
    k: pushed.clock,
    m: v.optional(v.number()),
    s: pushed.randomSeed,
    t: pushed.mutationTime,
    p: v.bytes(),
    i: v.optional(v.string()),
    w: v.optional(pagedValidator(pushedFieldValidator())),
    h: v.optional(
      pagedValidator(
        v.object({
          ...heldFieldValidator().fields,
          rows: pagedValidator(heldFieldValidator().fields.rows.element),
        }),
      ),
    ),
    d: pushed.idPaths,
    e: v.optional(v.number()),
    u: v.optional(v.number()),
    f: v.optional(pushed.files),
    r: v.optional(pushed.revisionCheckpoints),
    g: pushed.chain,
    q: v.optional(v.string()),
    b: v.optional(pagedValidator(unfoldedValidator())),
    o: pushed.oversize,
    x: pushed.failed,
    y: pushed.frames,
    z: pushed.claims,
    j: pushed.swaps,
  });
};
export type SentRecord = Infer<ReturnType<typeof sentValidator>>;

/** {@link Sent}: the record `sent` spells, every list it left absent empty. */
export function decodeSent(sent: SentRecord): Pushed {
  const ordinals = (count: number | undefined) =>
    Array.from({ length: count ?? 0 }, (_, ordinal) => ({ ordinal }));
  const prints = new Uint8Array(sent.p);
  if (prints.length < 8 || prints.length % 8 !== 0)
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "A record's prints are its fingerprint's eight bytes and eight bytes a row.",
    );
  const inserts = sent.i ?? "";
  for (const localId of Inserts.minted(inserts))
    if (Minted.split(localId) < 0)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A record's insert names no minted id.");
  return {
    functionName: sent.n,
    args: sent.a,
    counter: sent.c,
    clock: sent.k,
    minted: sent.m ?? 0,
    randomSeed: sent.s,
    mutationTime: sent.t,
    logicalFingerprint: Hex.encode(prints.subarray(0, 8)),
    ...(prints.length > 8 ? { rows: prints.slice(8).buffer } : {}),
    inserts,
    fields: sent.w === undefined ? [] : Paged.decode(sent.w),
    ...(sent.h === undefined
      ? {}
      : { held: Paged.decode(sent.h).map((held) => ({ ...held, rows: Paged.decode(held.rows) })) }),
    ...(sent.d === undefined ? {} : { idPaths: sent.d }),
    schedules: ordinals(sent.e),
    uploads: ordinals(sent.u),
    files: sent.f ?? [],
    revisionCheckpoints: sent.r ?? [],
    ...(sent.g === undefined ? {} : { chain: sent.g }),
    ...(sent.q === undefined ? {} : { reads: decodeReads(sent.q) }),
    ...(sent.b === undefined ? {} : { unfolded: Paged.decode(sent.b) }),
    ...(sent.o === undefined ? {} : { oversize: sent.o }),
    ...(sent.x === undefined ? {} : { failed: sent.x }),
    ...(sent.y === undefined ? {} : { frames: sent.y }),
    ...(sent.z === undefined ? {} : { claims: sent.z }),
    ...(sent.j === undefined ? {} : { swaps: sent.j }),
  };
}

/** {@link Reads}: the rows `q` spells, {@link Packed}. */
function decodeReads(q: string): { table: string; rowId: string }[] {
  const rows = Packed.decode(q);
  if (rows === undefined)
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A record's reads name a table and its rows.");
  return rows;
}

/**
 * A device's batch: its replica and the root that replica was first minted as, which a reclaim's
 * fresh replica keeps and every id prefix it inserts under belongs to, the newest counter whose
 * answer it holds, and its records; a device pushing another replica of its own principal's
 * records marks its batch `carried` ({@link CarriedLaw}); one carrying push 0 of a writer its
 * rotation moved records to states the retired writer's push it took over ({@link Moved}); the
 * current writer's names the writers it retired whose records it no longer holds ({@link Sealed}).
 */
const batchValidator = () =>
  v.object({
    kind: v.literal("batch"),
    epoch: epochValidator(),
    partition: v.optional(v.string()),
    replicaId: v.string(),
    replicaRoot: v.string(),
    acked: v.number(),
    /** {@link Front}: one less than the least stamp among the device's frames not yet admitted,
     * its clock when none is; absent for a store with no session, or a carried batch. */
    low: v.optional(v.number()),
    /** {@link Moved}: the retired writer's counter this replica's push 0 took over, stated by the
     * batch carrying push 0 of a writer its rotation moved records to. */
    from: v.optional(v.number()),
    /** {@link Sealed}: the writers its store retired none of whose records it holds queued, named
     * by the current writer's calls until one is answered. */
    retired: v.optional(v.array(v.string())),
    held: v.optional(heldCallValidator()),
    records: v.array(pushedValidator()),
    carried: v.optional(v.literal(true)),
    asked: v.optional(v.array(v.object({ counter: v.number(), seed: v.string() }))),
    /** {@link Hold}: the backlog the last `held` answer of the record of `counter` named,
     * which a resend's backlog must fall below. */
    waited: v.optional(v.object({ counter: v.number(), rows: v.number() })),
  });
export type Batch = Infer<ReturnType<typeof batchValidator>>;

/**
 * A batch as its device sends it ({@link EnvelopeLaw}): its wire contract, its root only where it
 * is another than the replica, `acked` absent where it holds no answer, `epoch` absent before any
 * reset, and each record a {@link sentValidator}.
 */
export const sentBatchValidator = () =>
  v.object({
    ...batchValidator().omit("replicaRoot", "acked", "epoch").fields,
    contract: contractValidator(),
    replicaRoot: v.optional(v.string()),
    acked: v.optional(v.number()),
    epoch: v.optional(v.string()),
    records: v.array(sentValidator()),
  });
export type SentBatch = Infer<ReturnType<typeof sentBatchValidator>>;

/** {@link EnvelopeLaw}: the batch `sent` spells, its records decoded. */
export function decodeSentBatch(sent: SentBatch): Batch {
  const { contract: _, ...batch } = sent;
  return {
    ...batch,
    replicaRoot: sent.replicaRoot ?? sent.replicaId,
    acked: sent.acked ?? -1,
    epoch: sent.epoch ?? null,
    records: sent.records.map(decodeSent),
  };
}

/**
 * A record's answer: its settlement or refusal, and the rows it wrote as the deployment holds them,
 * those its device holds as the run left them with no collaborative value as {@link Same} runs.
 */
export const recordAnswerValidator = () =>
  v.object({
    ...answerValidator().fields,
    rows: v.array(changeValidator()),
    same: v.optional(v.array(v.number())),
  });
export type RecordAnswer = Infer<ReturnType<typeof recordAnswerValidator>>;

/**
 * A record's answer as its device reads it ({@link Answered}): `readyThrough` absent where it is
 * the record's own counter, and `rows`, `same`, `fields`, `held` and its inserts, the hosted id each of
 * the record's inserts took by its place, `null` for one the run made no row for, each
 * {@link Paged} and absent where it names none.
 */
export const sentAnswerValidator = () =>
  v.object({
    ...answerValidator().omit("readyThrough", "effects", "fields", "held").fields,
    readyThrough: v.optional(v.number()),
    effects: v.optional(
      v.object({
        ...answeredEffectsValidator().omit("inserts").fields,
        inserts: v.optional(pagedValidator(v.union(v.string(), v.null()))),
      }),
    ),
    fields: v.optional(pagedValidator(answerValidator().fields.fields.element)),
    held: v.optional(pagedValidator(heldAnswerValidator())),
    rows: v.optional(pagedValidator(changeValidator())),
    same: v.optional(pagedValidator(v.number())),
  });
export type SentAnswer = Infer<ReturnType<typeof sentAnswerValidator>>;

/** {@link Answered}: `answer` as the device reads it, the answer of the record of `counter`. */
export function encodeAnswer(answer: RecordAnswer, counter: number | undefined): SentAnswer {
  const { readyThrough, rows, same, effects, fields, held, bare: _, ...rest } = answer;
  const sent: SentAnswer = rest;
  if (readyThrough !== counter) sent.readyThrough = readyThrough;
  if (rows.length > 0) sent.rows = Paged.encode(rows);
  if (same !== undefined && same.length > 0) sent.same = Paged.encode(same);
  if (fields !== undefined && fields.length > 0) sent.fields = Paged.encode(fields);
  if (held !== undefined && held.each.length > 0) sent.held = Paged.encode(Judged.decode(held));
  if (effects !== undefined) {
    const { inserts, ...made } = effects;
    sent.effects = made;
    if (inserts !== undefined && inserts.length > 0)
      sent.effects.inserts = Paged.encode(Taken.decode(inserts));
  }
  return sent;
}

const rowValidator = () => v.object({ table: v.string(), rowId: v.string() });

const leftValidator = () => ({
  written: v.array(rowValidator()),
  tails: v.array(v.object({ field: v.string(), tail: tailValidator() })),
  woken: v.array(v.object({ field: v.string(), job: v.string() })),
  born: v.array(v.object({ field: v.string(), kind: v.any() })),
  named: v.array(namedValidator()),
  numbers: v.array(v.object({ table: v.string(), number: v.number() })),
  unmetered: readValidator(),
  /** The held fields the record's run wrote at head through the hosted path, which a later record
   * of its run holding one of them stands past (docs/spec/fields/merge.yaml, Cut). */
  hosted: v.optional(v.array(v.object({ field: v.string() }))),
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
    same: recordAnswerValidator().fields.same,
    written: leftValidator().written,
    named: leftValidator().named,
    numbers: leftValidator().numbers,
    unmetered: readValidator(),
    heads: v.optional(v.array(wroteValidator())),
    contexts: v.number(),
  });
export type Postponed = Infer<ReturnType<typeof deferredValidator>>;

const preparedValidator = () =>
  v.object({
    rows: v.array(v.object({ table: v.string(), rowId: v.string(), row: v.any() })),
    seen: v.array(v.object({ field: v.string(), view: v.any() })),
    behind: v.boolean(),
    defers: v.boolean(),
    from: v.optional(v.array(v.object({ field: v.string(), value: v.optional(v.any()) }))),
  });

/** A held field's chunks as `embedded:pull` answers them once its control started, and as a push
 * answers them with each held member's status ({@link Indexed}). */
export const startedValidator = () =>
  v.object({
    kind: v.literal("started"),
    control: versionValidator(),
    seed: v.string(),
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
    members: v.optional(
      v.array(
        v.object({
          writer: v.string(),
          status: v.union(v.null(), statusValidator()),
          ready: v.optional(v.number()),
          index: v.optional(v.number()),
          next: v.optional(nextValidator()),
          sealed: v.optional(v.literal(true)),
        }),
      ),
    ),
    status: v.union(v.null(), statusValidator()),
    raw: v.optional(v.any()),
  });

/** {@link Follow} */
export const followedValidator = () =>
  startedValidator()
    .omit("kind", "router", "directory", "nested", "chunks", "maps", "raw")
    .extend({
      kind: v.literal("followed"),
      folds: v.array(
        v.object({
          counter: v.number(),
          nonce: v.string(),
          next: v.number(),
          records: v.bytes(),
          fronts: v.optional(v.bytes()),
        }),
      ),
    });

/** A held field holding no control: its row's version entry and its value's digest, the value a
 * first state would be born from ({@link Unlanded}); on a push's answer of a field it held bare,
 * `own`, the index its judge gave the pusher, which the row's `_id`s of its items name
 * ({@link Born}). */
export const unstartedValidator = () =>
  v.object({
    kind: v.literal("unstarted"),
    row: v.object({ version: v.optional(versionValidator()), digest: v.string() }),
    own: v.optional(v.number()),
  });

/** A held field the call folded in its write, and its chunks at the call's commit
 * ({@link Hold}); one born in the call, bare, unstarted with its row's digest ({@link Born}). */
export const landedValidator = () =>
  v.object({ field: v.string(), chunks: v.union(unstartedValidator(), startedValidator()) });
export type Landed = Infer<ReturnType<typeof landedValidator>>;

/** {@link Carried}, {@link Hosted} */
export const batchAnswerValidator = () =>
  v.object({
    answers: v.array(sentAnswerValidator()),
    room: v.number(),
    /** {@link Paged} */
    chunks: v.optional(pagedValidator(landedValidator())),
    /** {@link Hosted} */
    trace: v.object({
      segments: v.array(v.object({ name: v.string(), ms: v.number() })),
      read: v.number(),
      written: v.number(),
      contexts: v.number(),
    }),
  });
export type BatchAnswer = Infer<ReturnType<typeof batchAnswerValidator>>;

/**
 * What a device's record of a replicated mutation carries to the mutation's transport, the key of
 * its pusher's principal among it, which the push call resolved once ({@link Principal}).
 */
export const replayValidator = () =>
  v.object({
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
    /** The held fields the call's records before the record logged, which its hold folds only at
     * its end: a run writing one through the hosted path ends the call before the record
     * (docs/spec/fields/merge.yaml, Cut). */
    holds: v.optional(v.array(v.string())),
    tails: leftValidator().tails,
    woken: leftValidator().woken,
    named: leftValidator().named,
    numbers: leftValidator().numbers,
    unmetered: readValidator(),
    room: v.optional(v.number()),
    run: v.optional(preparedValidator()),
    heads: v.optional(v.array(headValidator())),
    /** The call tried the hold of the rows of `heads` and it holds them, so a run that renders
     * them commits (docs/spec/fields/log.yaml, Deferred). */
    judged: v.optional(v.literal(true)),
    /** The rows the call tried the hold of before, past those its trial of the record or run
     * holds: a run writing any column of one ends before the record, which is tried with it
     * (docs/spec/fields/log.yaml, Hold). */
    tried: v.optional(v.array(rowValidator())),
    /** The rows a record of the call before it wrote by a held field the call did not try, whose
     * fold the hold at the call's end makes beside the row's other columns: a run writing a plain
     * column of one ends before the record, which is tried with it (docs/spec/fields/log.yaml,
     * Hold). */
    deferred: v.optional(v.array(rowValidator())),
    /** `chunks.hold`'s trial of the rows a record replayed alone wrote of those its call tried,
     * which its replay makes once its run wrote them and before it ends, thrown out whole where it
     * does not hold (docs/spec/fields/log.yaml, Hold). The component checks it. */
    trial: v.optional(v.any()),
    stood: v.optional(v.array(stoodValidator())),
    /** {@link Reads}: for a record replayed alone, the tables holding a field a record before it
     * named and the rows it was handed besides its own, a read of any other row of those tables
     * its miss. */
    need: v.optional(
      v.object({
        tables: v.array(v.string()),
        /** The rows, {@link Packed}. */
        rows: v.string(),
      }),
    ),
    /** {@link CarriedLaw}: the record was pushed by another device than its author's. */
    carried: v.optional(v.literal(true)),
    admission: v.optional(heldValidator()),
    /** `Meter.STARTS` (`component/meter.ts`): what each of `pushed.held` adds to its hold as it
     * starts it, which its handler's metrics show spent once its run writes it. */
    shown: v.optional(v.array(usageValidator())),
  });
export type Replay = Infer<ReturnType<typeof replayValidator>>;

/**
 * A record's replay as its run reads it: the rows its call's earlier records wrote, by
 * `table\u0000rowId`, the job each field they woke runs ({@link Runs}), and what each held field it
 * does not name reads. A shared run holds one of each for all its records and adds to them as each
 * returns.
 */
export type Rerun = Omit<Replay, "written" | "holds" | "woken" | "stood" | "deferred"> & {
  readonly written: ReadonlySet<string>;
  /** {@link Replay}'s `deferred`, by `table\u0000rowId`, which a shared run adds each of its
   * records' to as it returns. */
  readonly deferred?: ReadonlySet<string>;
  readonly holds?: ReadonlySet<string>;
  readonly woken: ReadonlyMap<string, string>;
  readonly stood: Stands;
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
export const runValidator = () =>
  v.object({
    ...replayValidator().omit("seq", "pushed", "run", "heads", "stood", "need", "shown").fields,
    first: v.optional(v.literal(true)),
    /** `chunks.hold`'s trial of the rows the run's records render or its call tried, which the run
     * makes with the records it commits before it ends, thrown out whole where it does not hold
     * (docs/spec/fields/log.yaml, Hold), a field's value crossing in the row `rows` hands where
     * that row holds it (`Folds.crossing`). The component checks it. */
    trial: v.optional(v.any()),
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
        heads: v.optional(v.array(headValidator())),
        judged: v.optional(v.literal(true)),
        stood: v.optional(v.array(stoodValidator())),
        shown: v.optional(v.array(usageValidator())),
      }),
    ),
  });
export type RunRequest = Infer<ReturnType<typeof runValidator>>;

/** {@link Hosted} */
export const ranValidator = () =>
  v.object({
    answers: v.array(replayedValidator()),
    contexts: v.number(),
    /** {@link Hosted} */
    spent: v.record(v.string(), v.number()),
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
 * A row a run wrote: whether it inserted it (and its insert's ordinal), deleted it, wrote it
 * plainly, and changed it so.
 */
export const touchedValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    inserted: v.boolean(),
    deleted: v.optional(v.literal(true)),
    plain: v.boolean(),
    changed: v.optional(v.literal(true)),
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
export const joinedValidator = () =>
  v.object({
    embeddedJoined: countersValidator(),
    named: v.array(namedValidator()),
    rows: v.array(touchedValidator()),
    fields: v.array(
      v.object({ table: v.string(), rowId: v.string(), field: v.string(), order: v.number() }),
    ),
    /** Those of `fields` a restore wrote last (docs/spec/mutations/revisions.yaml, Patch). */
    restored: v.optional(
      v.array(v.object({ table: v.string(), rowId: v.string(), field: v.string() })),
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

/** What a replicated mutation's transport answers: a record's replay, deferred or not, a nested
 * call's, or a forwarded call's value. */
export const transportedValidator = () =>
  v.union(replayedValidator(), deferredValidator(), joinedValidator(), forwardedValidator());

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

  static of(this: void, replicaId: string, contractId: string, pushed: Pushed): Envelope {
    return {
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
