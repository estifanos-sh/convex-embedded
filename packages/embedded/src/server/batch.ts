import { type Infer, type Value, v } from "convex/values";
import { budgetValidator } from "./nest";
import { cellValidator } from "./watched";

import { hostedError } from "../lib/error";
import { Minted } from "../lib/minted";
import { Inserts } from "./inserts";
import { Packed } from "./packed";
import { Paged, pagedValidator } from "./paged";
import { Crossed } from "./crossed";
import { sessionValidator } from "./session";
import {
  answeredEffectsValidator,
  answerValidator,
  epochValidator,
  errorValidator,
  heldAnswerValidator,
  resealValidator,
  callerValidator,
} from "../component/sequenced/answers";
import type { Envelope } from "../component/sequenced/claim";
import { Judged } from "../component/sequenced/judged";
import { Taken } from "../component/sequenced/taken";
import { readValidator } from "../component/meter";
import { changeValidator } from "../component/model";
import type { Same } from "./same";
import { namedValidator } from "../component/sequenced/lineage";
import { checkpointValidator, frameValidator } from "../component/viewed";
import { pushedValidator as loggingValidator, tailsValidator } from "../component/pushed";
import { carriedValidator } from "../component/carried";
import { appendValidator, appendedValidator } from "../component/keyring";
import { stoodValidator } from "../component/carrier";
import { droppedValidator } from "../component/sequenced/collect";
import { roomClaimValidator, roomFramedFields, roomUnitValidator } from "../component/room";
import { envelopedValidator } from "../component/senders";
import { pairValidator, versionValidator } from "../component/chunked/version";
import { rowValidator, writtenValidator } from "../schema/embedded";
import { enteredValidator, heldLeftValidator, placeValidator } from "../component/chunked/heads";
import { nextValidator } from "../component/status";
import type { Replayed as Files } from "../../../../docs/spec/files/storage.yaml";
import type {
  Carried as CarriedLaw,
  Claim,
  Resend,
  Unbound,
} from "../../../../docs/spec/mutations/admission.yaml";
import type { Run } from "../../../../docs/spec/mutations/replay.yaml";
import type { Hosted } from "../../../../docs/spec/sync/status.yaml";
import type {
  Answered,
  Batch,
  Forward as ForwardLaw,
  Refused as RefusedLaw,
  Sent as EnvelopeLaw,
  Sent,
  Untyped,
} from "../../../../docs/spec/sync/push.yaml";
import type {
  Born,
  Faithful,
  Follow,
  Hold,
  Reads,
  Snapshot,
  Confirmed,
  Unstarted,
  Digested,
} from "../../../../docs/spec/fields/log.yaml";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Borne } from "../../../../docs/spec/sync/keys.yaml";
import type { Framed, Seated as SeatedLaw } from "../../../../docs/spec/mutations/nested.yaml";
import type {
  Departed,
  Indexed,
  Moved,
  Signed,
  Superseded as SupersededLaw,
  Headed,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Audience, Opened, Image, Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { CapabilityRefused, Reasked, Renewed } from "../../../../docs/spec/fields/feeds.yaml";

/**
 * The wire contract id every request carries ({@link EnvelopeLaw}). Any string here, so a replica
 * built against another contract reaches the handler, where `wireContractId` answers it
 * `EMBEDDED_PROTOCOL_MISMATCH` rather than an untyped argument error.
 */
export const contractValidator = () => v.string();

/** {@link Faithful}, {@link Stated} */
export const pushedFieldValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    row: v.bytes(),
    cap: v.optional(v.string()),
    upTo: v.optional(v.int64()),
    argument: v.optional(v.string()),
    delta: v.optional(v.bytes()),
    /** {@link Digested}: the digest of the value its device seeded a field of a row it inserted
     * from, carried until the device holds the field's log. */
    seed: v.optional(v.string()),
  });
export type PushedField = Infer<ReturnType<typeof pushedFieldValidator>>;

/** A record's write of a field the device holds as chunks: its rows as minted at send, one a
 * container it changed by its address (root first, then `Fold.addresses` order), the argument
 * it took as its declared whole value and that argument's edit where it differs from the row, and
 * the pair its call keyed against ({@link Digested}). */
/** A held field by its row and its reference, as a device names one it holds a record of that no
 * fold folded ({@link Batch}). */
export const unfoldedValidator = () => v.object({ ...cellFields(), field: v.string() });

/** A held field's place: its row and its name there. */
export const cellFields = () => ({ ...rowValidator().fields, name: v.string() });

export const heldFieldValidator = () =>
  v.object({
    ...unfoldedValidator().fields,
    counter: v.number(),
    rows: v.array(v.object({ address: v.array(v.string()), row: v.bytes() })),
    argument: v.optional(v.string()),
    edit: v.optional(v.bytes()),
    pair: pairValidator(),
    /** Its call wrote the kind's empty value, a removal among them (fields/log.yaml, Removed). */
    emptied: v.optional(v.literal(true)),
  });
export type HeldField = Infer<ReturnType<typeof heldFieldValidator>>;

/** What a record's handler left of a field held as chunks, absent when that is its `expected`:
 * `kept` where it left the value it read. */
export const wroteValidator = () =>
  v.object({
    ...cellFields(),
    written: v.optional(v.any()),
    /** The handler wrote the items its record added new, `expected`'s unminted form. */
    unminted: v.optional(v.literal(true)),
    /** `written` is what a restore wrote back, the row's value, which stands for the record's ops:
     * they apply as authored over what landed since, `written` never its correction
     * (docs/spec/mutations/revisions.yaml, Patch). */
    restored: v.optional(v.literal(true)),
    kept: v.optional(v.literal(true)),
    /** The handler wrote nothing of the field, so its row holds what it held before. */
    unwritten: v.optional(v.literal(true)),
    /** The handler wrote `expected` spelled hosted, by the ids the call found and those its run
     * took or found: the digest of what it wrote, which the call's spelling of `expected` holds
     * to, so the value crosses no call (docs/spec/fields/lineage.yaml, Respelled). */
    respelled: v.optional(v.string()),
  });
export type Wrote = Infer<ReturnType<typeof wroteValidator>>;

/** A call's writer of its held rows, the writers of the placed records the device holds under no
 * dictionary index (its chunks name them, {@link Indexed}), and whether its check reads every
 * chunk. */
export const heldCallValidator = () =>
  v.object({
    writer: v.string(),
    members: v.array(v.string()),
    whole: v.boolean(),
    /** The commit timestamp of the writer's last answered call (`MutationResponse.ts`). */
    after: v.optional(v.int64()),
  });
export type HeldCall = Infer<ReturnType<typeof heldCallValidator>>;

/** {@link HeldCall} as a call's run carries it to `fields.push`. */
export const carriedCallValidator = () => v.object({ writer: v.string(), whole: v.boolean() });

export type { HeldAnswer } from "../component/sequenced/answers";

/** {@link Image}, {@link Opened}, {@link Departed} */
export const sealedImageValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    reads: v.array(v.bytes()),
    envelope: v.bytes(),
  });
export type SealedImage = Infer<ReturnType<typeof sealedImageValidator>>;

/** {@link Untyped}, {@link RefusedLaw} */
export const failedValidator = () =>
  v.object({
    error: errorValidator(),
    gone: v.optional(v.array(rowValidator())),
    claims: v.optional(v.array(roomClaimValidator())),
  });

/** {@link Run}, {@link Files}, {@link Signed}, {@link Answered}, {@link Headed}, {@link SupersededLaw}, {@link Departed} */
export const pushedValidator = () =>
  v.object({
    functionName: v.string(),
    args: v.any(),
    counter: v.number(),
    clock: v.number(),
    minted: v.number(),
    fields: v.array(pushedFieldValidator()),
    held: v.optional(v.array(heldFieldValidator())),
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
    /** docs/spec/sync/push.yaml, Resent */
    prepared: v.optional(v.literal(true)),
    /** docs/spec/sync/keys.yaml, Resealed */
    resealed: v.optional(v.array(v.bytes())),
    /** The eight-byte digest of each row it wrote as its device holds it. */
    rows: v.optional(v.bytes()),
    /** {@link Reads}: the rows of tables holding held fields its device's run read. */
    reads: v.optional(v.array(rowValidator())),
    /** {@link Batch}: each held field of those rows that holds a record of its device no fold
     * folded, which the call's check reads `S` of. */
    unfolded: v.optional(v.array(unfoldedValidator())),
    /** {@link Untyped}, {@link RefusedLaw} */
    failed: v.optional(failedValidator()),
    ...roomFramedFields(),
    /** {@link Image} */
    sealed: v.optional(v.array(sealedImageValidator())),
    /** {@link Borne} */
    roots: v.optional(v.array(appendedValidator())),
  });
export type Pushed = Infer<ReturnType<typeof pushedValidator>>;

/**
 * A record as its device sends it ({@link Sent}), each key one letter: `n` its function, `a` its
 * arguments, `c` its counter, `k` its clock, `m` the ids it minted (absent for none), `s` its seed,
 * `t` its time, `p` the eight-byte print of each row it wrote, `i` the id it
 * minted for each row it inserted, which names the row's table, joined by `,`, `w` its fields' rows
 * and `h` its held fields, each {@link Paged}, a held field's rows too, `d` its id paths, `e` and `u` how many functions it scheduled and upload URLs it made,
 * `f` its files, `q` the rows its run read ({@link Reads}) as one {@link Packed} string, `b` the
 * held fields of those rows that hold a record of its device no fold folded, {@link Paged}, `r` its
 * revision checkpoints, `o` and `x` a stub's size and failure, `y` its room frames, `z` its claims of foreign room records, `j` the
 * sealed values its device sealed at the run's commit ({@link Image}) and `g` the roots of the
 * audience rows it inserted ({@link Borne}), `v` that it goes prepared first (docs/spec/sync/push.yaml,
 * Resent), `l` the handles a `reseal` named (docs/spec/sync/keys.yaml, Resealed). A list it holds nothing in is absent.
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
    p: v.optional(v.bytes()),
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
    q: v.optional(v.string()),
    b: v.optional(pagedValidator(unfoldedValidator())),
    o: pushed.oversize,
    x: pushed.failed,
    y: pushed.frames,
    z: pushed.claims,
    j: pushed.sealed,
    g: pushed.roots,
    v: pushed.prepared,
    l: pushed.resealed,
  });
};
export type SentRecord = Infer<ReturnType<typeof sentValidator>>;

/** {@link Sent}: the record `sent` spells, every list it left absent empty. */
export function decodeSent(sent: SentRecord): Pushed {
  const ordinals = (count: number | undefined) =>
    Array.from({ length: count ?? 0 }, (_, ordinal) => ({ ordinal }));
  if (sent.p !== undefined && (sent.p.byteLength === 0 || sent.p.byteLength % 8 !== 0))
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A record's prints are eight bytes a row.");
  const inserts = sent.i ?? "";
  for (const localId of new Inserts(inserts).minted)
    if (Minted.decode(localId) === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A record's insert names no minted id.");
  return {
    functionName: sent.n,
    args: sent.a,
    counter: sent.c,
    clock: sent.k,
    minted: sent.m ?? 0,
    randomSeed: sent.s,
    mutationTime: sent.t,
    ...(sent.p === undefined ? {} : { rows: sent.p }),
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
    ...(sent.q === undefined ? {} : { reads: decodeReads(sent.q) }),
    ...(sent.b === undefined ? {} : { unfolded: Paged.decode(sent.b) }),
    ...(sent.o === undefined ? {} : { oversize: sent.o }),
    ...(sent.x === undefined ? {} : { failed: sent.x }),
    ...(sent.y === undefined ? {} : { frames: sent.y }),
    ...(sent.z === undefined ? {} : { claims: sent.z }),
    ...(sent.j === undefined ? {} : { sealed: sent.j }),
    ...(sent.g === undefined ? {} : { roots: sent.g }),
    ...(sent.v === undefined ? {} : { prepared: sent.v }),
    ...(sent.l === undefined ? {} : { resealed: sent.l }),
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
 * A device's push: its replica and the root that replica was first minted as, which a reclaim's
 * fresh replica keeps and every id prefix it inserts under belongs to, the newest counter whose
 * answer it holds, its one record ({@link Batch}), absent where the call only asks answers, marked
 * `replayed` for a retired writer's ({@link Resend}); a device pushing another replica of its own
 * principal's record marks its push `carried` ({@link CarriedLaw}); one carrying push 0 of a writer
 * its rotation moved records to states the retired writer's push it took over ({@link Moved}); the
 * current writer's names the writers it retired whose records it no longer holds ({@link Sealed}).
 */
const pushValidator = () =>
  v.object({
    kind: v.literal("push"),
    epoch: epochValidator(),
    replayed: v.optional(v.literal(true)),
    partition: v.optional(v.string()),
    replicaId: v.string(),
    replicaRoot: v.string(),
    acked: v.number(),
    /** {@link Moved}: the retired writer's counter this replica's push 0 took over, stated by the
     * call carrying push 0 of a writer its rotation moved records to, with that writer. */
    from: v.optional(v.number()),
    succeeds: v.optional(v.string()),
    /** {@link Sealed}: the writers its store retired none of whose records it holds queued, named
     * by the current writer's calls until one is answered. */
    retired: v.optional(v.array(v.string())),
    held: v.optional(heldCallValidator()),
    records: v.array(pushedValidator()),
    carried: v.optional(v.literal(true)),
    asked: v.optional(v.array(v.object({ counter: v.number(), seed: v.string() }))),
  });
export type Push = Infer<ReturnType<typeof pushValidator>>;

/**
 * A push as its device sends it ({@link EnvelopeLaw}): its wire contract, its root only where it
 * is another than the replica, `acked` absent where it holds no answer, `epoch` absent before any
 * reset, and its records in counter order, each a {@link sentValidator} ({@link Batch}).
 */
export const sentPushValidator = () =>
  v.object({
    ...pushValidator().omit("replicaRoot", "acked", "epoch", "records").fields,
    contract: contractValidator(),
    replicaRoot: v.optional(v.string()),
    acked: v.optional(v.number()),
    epoch: v.optional(v.string()),
    records: v.optional(v.array(sentValidator())),
  });
export type SentPush = Infer<ReturnType<typeof sentPushValidator>>;

/** {@link EnvelopeLaw}, {@link Batch} */
export function decodeSentPush(sent: SentPush): Push {
  const { contract: _, records = [], ...push } = sent;
  return {
    ...push,
    replicaRoot: sent.replicaRoot ?? sent.replicaId,
    acked: sent.acked ?? -1,
    epoch: sent.epoch ?? null,
    records: records.map((record) => decodeSent(record)),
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
    ...answerValidator().omit("readyThrough", "effects", "fields", "held", "reseal").fields,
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
    /** docs/spec/sync/keys.yaml, Resealed */
    reseal: v.optional(pagedValidator(resealValidator())),
  });
export type SentAnswer = Infer<ReturnType<typeof sentAnswerValidator>>;

/** {@link Answered}: `answer` as the device reads it, the answer of the record of `counter`. */
export function encodeAnswer(answer: RecordAnswer, counter: number | undefined): SentAnswer {
  const { readyThrough, rows, same, effects, fields, held, reseal, bare: _, ...rest } = answer;
  const sent: SentAnswer = rest;
  if (readyThrough !== counter) sent.readyThrough = readyThrough;
  if (rows.length > 0) sent.rows = Paged.encode(rows);
  if (same !== undefined && same.length > 0) sent.same = Paged.encode(same);
  if (fields !== undefined && fields.length > 0) sent.fields = Paged.encode(fields);
  if (held !== undefined && held.each.length > 0) sent.held = Paged.encode(Judged.decode(held));
  if (reseal !== undefined && reseal.length > 0) sent.reseal = Paged.encode(reseal);
  if (effects !== undefined) {
    const { inserts, ...made } = effects;
    sent.effects = made;
    if (inserts !== undefined && inserts.length > 0)
      sent.effects.inserts = Paged.encode(Taken.decode(inserts));
  }
  return sent;
}

const leftValidator = () => ({
  written: v.array(rowValidator()),
  woken: v.array(v.object({ field: v.string(), job: v.string() })),
  named: v.array(namedValidator()),
  numbers: v.array(v.object({ table: v.string(), number: v.number() })),
});

/** A held field's chunks as `embedded:pull` answers them once its control started, and as a push
 * answers them with each held member's index ({@link Indexed}). */
export const startedValidator = () =>
  v.object({
    kind: v.literal("started"),
    control: versionValidator(),
    seed: v.string(),
    seeded: v.optional(versionValidator()),
    row: v.object({ version: v.optional(versionValidator()), digest: v.string() }),
    router: v.bytes(),
    directory: v.optional(v.bytes()),
    nested: v.array(
      v.object({
        address: v.array(v.string()),
        router: v.bytes(),
        directory: v.optional(v.bytes()),
        /** docs/spec/fields/kinds.yaml, Composed */
        docs: v.optional(v.array(v.object({ inc: v.number(), chunk: v.bytes() }))),
        maps: v.optional(v.array(v.bytes())),
      }),
    ),
    chunks: v.array(v.object({ inc: v.number(), chunk: v.bytes() })),
    maps: v.array(v.bytes()),
    /** docs/spec/fields/merge.yaml, Floor */
    retired: v.optional(v.number()),
    own: v.optional(v.number()),
    /** docs/spec/sync/reclaim.yaml, Ahead */
    folded: v.optional(v.number()),
    members: v.optional(
      v.array(
        v.object({
          writer: v.string(),
          ready: v.optional(v.number()),
          index: v.optional(v.number()),
          next: v.optional(nextValidator()),
          sealed: v.optional(v.literal(true)),
          /** docs/spec/sync/peers.yaml, Placed */
          folded: v.optional(v.number()),
        }),
      ),
    ),
    raw: v.optional(v.any()),
  });

/** {@link Follow}, {@link CapabilityRefused} */
export const refusedFollowValidator = () =>
  v.object({
    kind: v.literal("refused"),
    refusal: v.union(v.literal("capabilityMissing"), v.literal("capabilityForeign")),
  });

/** {@link Renewed} */
export const renewedFollowValidator = () => v.object({ kind: v.literal("renew") });

/** {@link Follow} */
export const followedValidator = () =>
  startedValidator()
    .omit("kind", "router", "directory", "nested", "chunks", "maps", "retired", "raw")
    .extend({
      kind: v.literal("followed"),
      folds: v.array(
        v.object({
          counter: v.number(),
          nonce: v.string(),
          next: v.number(),
          records: v.bytes(),
          entries: v.bytes(),
        }),
      ),
    });

/** A held field holding no control: its row's version entry and its value's digest, the value a
 * first state would be born from ({@link Unstarted}); on a push's answer of a field it held bare,
 * `own`, the index its judge gave the pusher, which the row's `_id`s of its items name
 * ({@link Born}); on a follow's, the value where the device's seed differs ({@link Confirmed}). */
export const unstartedValidator = () =>
  v.object({
    kind: v.literal("unstarted"),
    row: v.object({ version: v.optional(versionValidator()), digest: v.string() }),
    own: v.optional(v.number()),
    value: v.optional(v.any()),
  });

/** A held field the call folded in its write, and its chunks at the call's commit
 * ({@link Hold}); one born in the call, bare, unstarted with its row's digest ({@link Born}). */
export const landedValidator = () =>
  v.object({ field: v.string(), chunks: v.union(unstartedValidator(), startedValidator()) });
export type Landed = Infer<ReturnType<typeof landedValidator>>;

/** {@link Reasked} */
export const grantedValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    caps: v.array(v.object({ field: v.string(), cap: v.string(), upTo: v.int64() })),
  });
export type Granted = Infer<ReturnType<typeof grantedValidator>>;

/** {@link Batch}, {@link Hosted}, {@link Unbound}: the asked counters' answers in order, then the record's. */
export const pushAnswerValidator = () =>
  v.object({
    answers: v.array(sentAnswerValidator()),
    /** {@link Paged} */
    chunks: v.optional(pagedValidator(landedValidator())),
    /** {@link Reasked} */
    grants: v.optional(pagedValidator(grantedValidator())),
    unbound: v.optional(v.literal(true)),
    /** {@link Hosted} */
    trace: v.object({
      segments: v.array(v.object({ name: v.string(), ms: v.number() })),
      read: v.number(),
      written: v.number(),
      contexts: v.number(),
    }),
  });
export type PushAnswer = Infer<ReturnType<typeof pushAnswerValidator>>;
/** {@link Batch} */
export const passedValidator = () => v.object({ answer: pushAnswerValidator(), filed: v.number() });
export type Passed = Infer<ReturnType<typeof passedValidator>>;
/** {@link Hold} */
export const routedAnswerCrossing = new Crossed(passedValidator);
/** {@link Hold} */
export const routedValidator = () =>
  v.object({
    push: pushValidator().omit("records"),
    records: v.array(crossedValidator()),
    /** docs/spec/sync/push.yaml, Refused */
    ended: v.optional(crossedRunValidator()),
    /** docs/spec/fields/log.yaml, Snapshot */
    behind: v.optional(v.literal(true)),
    session: v.optional(sessionValidator()),
    /** docs/spec/errors/codes.yaml, Forged */
    token: v.string(),
  });
export type Routed = Infer<ReturnType<typeof routedValidator>>;
/** {@link Hold} */
export const routedCrossing = new Crossed(routedValidator);

/**
 * What a device's record of a replicated mutation carries to the mutation's transport, the key of
 * its pusher's principal among it, which the push call resolved once ({@link Principal}).
 */
export const replayValidator = () =>
  v.object({
    replicaId: v.string(),
    replicaRoot: v.string(),
    epoch: epochValidator(),
    acked: v.number(),
    /** {@link Moved} */
    moved: v.optional(v.object({ from: v.number(), succeeds: v.string() })),
    seq: v.number(),
    pushed: pushedValidator().omit("args"),
    held: v.optional(carriedCallValidator()),
    /** {@link CarriedLaw}: the record was pushed by another device than its author's. */
    carried: v.optional(v.literal(true)),
  });

/** {@link SeatedLaw} */
/** docs/spec/fields/log.yaml, Prepared */
export const bornValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    row: v.record(v.string(), v.any()),
    /** docs/spec/runtime/limits/transactions.yaml, Ranged */
    bytes: v.number(),
  });

/** {@link Hold}, {@link SeatedLaw} */
export const patchValidator = () =>
  v.object({
    rendered: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        field: v.string(),
        value: v.optional(v.any()),
      }),
    ),
  });
export type Patch = Infer<ReturnType<typeof patchValidator>>;

/** {@link Snapshot} */
export const handedRowValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), row: v.any() });
export type HandedRow = Infer<ReturnType<typeof handedRowValidator>>;

/** {@link Rooted} */

/** {@link Rooted} */
export const rootValidator = () =>
  v.object({
    table: v.string(),
    row: v.string(),
    rooted: v.union(v.literal("keyed"), v.literal("keyless"), v.literal("unrooted")),
  });
export type Root = Infer<ReturnType<typeof rootValidator>>;

/** docs/spec/sync/push.yaml, Resent */
export const preparedValidator = () =>
  v.object({
    argued: v.array(v.object({ argument: v.string(), value: v.any() })),
    /** docs/spec/fields/lineage.yaml, Respelled */
    expected: v.array(
      v.object({
        field: v.string(),
        digest: v.string(),
        unminted: v.optional(v.string()),
        spelled: v.optional(v.string()),
      }),
    ),
    /** {@link Files} */
    files: v.array(v.union(carriedValidator(), v.null())),
  });
/** docs/spec/sync/push.yaml, Resent */
export const preparedCrossing = new Crossed(preparedValidator);

/** {@link Hold} */
export const stepValidator = () =>
  v.object({
    ...replayValidator().fields,
    functionName: v.string(),
    args: v.any(),
    /** docs/spec/sync/push.yaml, Resent */
    prepared: v.optional(preparedValidator()),
  });
export type Step = Infer<ReturnType<typeof stepValidator>>;

/** A held field's value its record's run left in a row the record inserted ({@link Born}). */
const heldValueValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), name: v.string(), value: v.any() });
export type HeldValue = Infer<ReturnType<typeof heldValueValidator>>;

/** docs/spec/fields/lineage.yaml, Inline */
const refiledValidator = () =>
  v.array(v.object({ table: v.string(), rowId: v.string(), pairs: v.bytes() }));
export type Refiled = Infer<ReturnType<typeof refiledValidator>>;

/** {@link Hold} */
export const steppedValidator = () =>
  v.object({
    /** {@link Hold} */
    push: v.object({
      ...loggingValidator().omit("envelope").fields,
      tails: tailsValidator(),
    }),
    kinds: v.array(v.object({ field: v.string(), kind: v.any() })),
    /** {@link Rendered} */
    digests: v.array(v.object({ field: v.string(), digest: v.string() })),
    rows: v.array(changeValidator()),
    same: recordAnswerValidator().fields.same,
    contexts: v.number(),
    dropped: v.array(droppedValidator()),
    held: v.optional(
      v.object({
        wrote: v.array(rowValidator()),
        gone: v.array(rowValidator()),
        held: v.array(heldLeftValidator()),
        left: v.array(heldValueValidator()),
        spelled: v.array(v.object({ id: v.string(), lineage: v.string() })),
        /** docs/spec/fields/merge.yaml, Cut */
        hosted: v.optional(
          v.array(
            v.object({
              field: v.string(),
              table: v.string(),
              rowId: v.string(),
              name: v.string(),
              value: v.any(),
              writer: v.string(),
              index: v.number(),
              records: v.bytes(),
            }),
          ),
        ),
      }),
    ),
    /** docs/spec/fields/log.yaml, Prepared */
    born: v.array(bornValidator()),
    /** docs/spec/fields/lineage.yaml, Inline */
    refiled: v.optional(refiledValidator()),
    /** docs/spec/fields/log.yaml, Prepared */
    argued: arguedValidator(),
    /** {@link Files} */
    files: v.array(claimValidator()),
    /** {@link Rooted} */
    audiences: v.array(deferralValidator().fields.root),
    /** docs/spec/fields/merge.yaml, Floor */
    outweighed: v.optional(v.array(v.string())),
    /** docs/spec/runtime/limits/transactions.yaml, Ranged */
    owing: v.optional(
      pagedValidator(
        v.object({
          table: v.string(),
          rowId: v.string(),
          bytes: v.number(),
          versions: v.optional(v.number()),
        }),
      ),
    ),
  });
/** {@link Hold} */
export type Owed = {
  readonly table: string;
  readonly id: string;
  readonly set: Record<string, Value | undefined>;
  readonly unset: readonly string[];
  readonly bytes: number;
};
/** {@link Hold} */
export type Submission = Infer<ReturnType<typeof steppedValidator>>;
export type Stepped = Submission & {
  readonly owed: readonly Owed[];
  readonly seated: readonly Pick<Owed, "table" | "id" | "set">[];
  /** docs/spec/sync/push.yaml, Batch */
  readonly ends: boolean;
  /** docs/spec/sync/push.yaml, Refused */
  readonly wrote: boolean;
};
/** {@link Hold} */
export const steppedCrossing = new Crossed(steppedValidator);
/** docs/spec/fields/merge.yaml, Cut */
export type HostedRow = NonNullable<NonNullable<Stepped["held"]>["hosted"]>[number];

/** {@link Hold} */
export const crossedValidator = () =>
  v.object({
    pushed: pushedValidator(),
    /** {@link Borne} */
    resent: v.optional(v.array(appendValidator())),
    /** {@link Borne} */
    stood: v.optional(v.array(stoodValidator())),
    /** {@link Stub} */
    unrun: v.optional(v.object({ error: errorValidator(), gone: v.array(droppedValidator()) })),
  });

/** {@link Hold} */
export const thrownValidator = () =>
  v.object({
    error: errorValidator(),
    /** {@link Rooted} */
    audiences: v.array(deferralValidator().fields.root),
    /** docs/spec/fields/log.yaml, Prepared */
    argued: arguedValidator(),
    /** docs/spec/files/storage.yaml, Replayed */
    files: v.array(claimValidator()),
  });
export type Thrown = Infer<ReturnType<typeof thrownValidator>>;

/** {@link Hold} */
export const judgmentValidator = () =>
  v.union(
    v.object({ kind: v.literal("stale") }),
    v.object({
      kind: v.literal("refused"),
      error: errorValidator(),
      held: v.optional(v.array(heldAnswerValidator())),
    }),
    v.object({ kind: v.literal("again") }),
    /** docs/spec/sync/keys.yaml, Resealed */
    v.object({ kind: v.literal("reseal"), reseal: v.array(resealValidator()) }),
  );
export type Judgment = Infer<ReturnType<typeof judgmentValidator>>;

/** docs/spec/sync/push.yaml, Refused */
export const endedValidator = () =>
  v.union(
    v.object({ kind: v.literal("judged"), judgment: judgmentValidator() }),
    v.object({ kind: v.literal("thrown"), thrown: thrownValidator() }),
  );
export type Ended = Infer<ReturnType<typeof endedValidator>>;

/** {@link Hold}, docs/spec/sync/push.yaml, Refused */
export const unfiledValidator = () =>
  v.union(
    v.object({ kind: v.literal("prepared"), step: v.any() }),
    v.object({ kind: v.literal("thrown"), thrown: thrownValidator(), wrote: v.boolean() }),
    v.object({
      kind: v.literal("judged"),
      judgment: judgmentValidator(),
      admission: v.optional(v.any()),
    }),
    v.object({
      kind: v.literal("short"),
      stood: v.number(),
      ended: v.optional(endedValidator()),
    }),
    v.object({ kind: v.literal("alone"), wrote: v.boolean() }),
  );
export type Unfile = Infer<ReturnType<typeof unfiledValidator>>;
/** {@link Hold} */
export const unfiledCrossing = new Crossed(unfiledValidator);

/** {@link Hold}, docs/spec/sync/push.yaml, Refused, Resent */
export const runValidator = () =>
  v.union(
    v.object({ kind: v.literal("ran"), ran: v.any(), wrote: v.boolean() }),
    v.object({ kind: v.literal("prepare") }),
    v.object({ kind: v.literal("thrown"), thrown: thrownValidator() }),
    v.object({
      kind: v.literal("judged"),
      judgment: judgmentValidator(),
      admission: v.optional(v.any()),
    }),
  );

/** {@link Hold} */
export const crossedRunValidator = () =>
  v.object({ ...crossedValidator().fields, run: v.optional(runValidator()) });
export type Crossable = Infer<ReturnType<typeof crossedRunValidator>>;

/** {@link Hold} */
export const crossingValidator = () =>
  v.object({
    ...pushValidator().omit("kind", "records", "held").fields,
    caller: callerValidator(),
    held: v.optional(heldCallValidator()),
    records: v.array(crossedRunValidator()),
    places: pagedValidator(placeValidator()),
    rows: pagedValidator(handedRowValidator()),
    /** {@link Reasked} */
    caps: v.optional(v.literal(true)),
  });
export type CrossingArgs = Infer<ReturnType<typeof crossingValidator>>;

/** {@link Hold} */
export const finalValidator = () =>
  v.object({
    ...patchValidator().fields,
    filed: v.number(),
    entered: pagedValidator(enteredValidator()),
    /** docs/spec/sync/peers.yaml, Housed */
    units: v.array(writtenValidator()),
  });
export type Final = Infer<ReturnType<typeof finalValidator>>;

/** {@link Unbound} */
export const crossAnswerValidator = () =>
  v.object({
    answers: v.array(
      v.object({ ...recordAnswerValidator().fields, counter: v.optional(v.number()) }),
    ),
    chunks: v.optional(pagedValidator(landedValidator())),
    contexts: v.number(),
    segments: v.array(v.object({ name: v.string(), ms: v.number() })),
    final: finalValidator(),
    caps: v.optional(v.bytes()),
    unbound: v.optional(v.literal(true)),
    /** docs/spec/mutations/admission.yaml, Session */
    identity: v.optional(v.string()),
  });
export type CrossAnswer = Infer<ReturnType<typeof crossAnswerValidator>>;

/** docs/spec/storage/outbox.md, Twice */
export interface ForwardAsk {
  readonly replicaId: string;
  readonly mutationId: string;
  readonly next?: number;
  /** docs/spec/sync/reset.md, Pushed; docs/spec/mutations/online.yaml, Barrier */
  readonly epoch?: string | null;
  readonly outcome: ForwardOutcome;
}

/** docs/spec/mutations/replay.yaml, Transport */
export type CrossAsk = {
  readonly request: CrossingArgs | { readonly forwarded: ForwardAsk };
};
export type CrossReply =
  | CrossAnswer
  | { readonly embeddedUnfiled: Unfile }
  | { readonly kept: ForwardOutcome | "reclaimed" | "moved" | null };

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

/** docs/spec/fields/log.yaml, Prepared */
export const arguedValidator = () =>
  v.array(v.object({ argument: v.string(), digest: v.string() }));

/**
 * A file a device's run stored, by its ordinal among the files the run stored: what the replica's
 * upload bound, or `null` where none did.
 */
/** {@link Files} */
export const claimValidator = () =>
  v.object({ ordinal: v.number(), storageId: v.string(), sha256: v.string(), size: v.number() });
export type Claim = Infer<ReturnType<typeof claimValidator>>;

export const filedValidator = () =>
  v.object({
    ordinal: v.number(),
    frame: frameValidator(),
    file: v.union(carriedValidator(), v.null(), v.object({ claimed: v.string() })),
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
    /** docs/spec/fields/lineage.yaml, Inline */
    inserts: v.string(),
    files: v.array(filedValidator()),
    checkpoints: v.array(checkpointValidator()),
  });
export type JoinReplay = Infer<ReturnType<typeof joinReplayValidator>>;

/** docs/spec/runtime/limits/transactions.yaml, Guarded */
export const loadedValidator = () => v.string();

/**
 * What a replicated mutation's nested call of another carries to the callee's transport: how far
 * its caller has gone, a device's record's replay, the state the nested call's generator starts
 * from and the caller's next draw.
 */
export const joinValidator = () =>
  v.object({
    counters: countersValidator(),
    replay: v.optional(joinReplayValidator()),
    entropy: v.optional(v.number()),
    unmetered: readValidator(),
    named: v.array(namedValidator()),
    /** The table numbers the caller learned, so the callee's reads of an id find its table at once. */
    numbers: leftValidator().numbers,
    /** {@link CarriedLaw}: the joined run's record was pushed by another device than its author's. */
    carried: v.optional(v.literal(true)),
    /** docs/spec/sync/peers.yaml, Superseded */
    watched: v.optional(v.literal(true)),
    /** docs/spec/sync/peers.yaml, Housed */
    accounted: v.optional(v.literal(true)),
    /** docs/spec/runtime/meta.yaml, Nested */
    budget: v.optional(budgetValidator()),
    /** docs/spec/fields/lineage.yaml, Inline */
    deleted: v.optional(v.array(rowValidator())),
    /** docs/spec/errors/codes.yaml, Forged */
    token: v.string(),
    /** docs/spec/runtime/limits/transactions.yaml, Guarded */
    loaded: loadedValidator(),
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

/** docs/spec/fields/sealed.yaml, Rooted */
export const cancelValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), field: v.optional(v.string()) });
export type Cancel = Infer<ReturnType<typeof cancelValidator>>;

/** docs/spec/fields/sealed.yaml, Rooted */
export const deferralValidator = () =>
  cancelValidator().extend({
    root: v.object({
      table: v.string(),
      row: v.string(),
      refuse: v.array(v.union(v.literal("keyed"), v.literal("keyless"), v.literal("unrooted"))),
      message: v.string(),
    }),
  });
export type Deferral = Infer<ReturnType<typeof deferralValidator>>;

/** {@link Audience} */
const priorValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    audience: v.string(),
    digest: v.string(),
  });
export type Prior = Infer<ReturnType<typeof priorValidator>>;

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
    /** docs/spec/fields/sealed.yaml, Rooted */
    roots: v.optional(v.array(deferralValidator())),
    /** docs/spec/fields/sealed.yaml, Rooted */
    admitted: v.optional(v.array(v.object({ table: v.string(), id: v.string() }))),
    /** docs/spec/fields/sealed.yaml, Audience */
    priors: v.optional(v.array(priorValidator())),
    unmetered: readValidator(),
    /** docs/spec/sync/peers.yaml, Superseded */
    read: v.optional(v.array(cellValidator())),
    /** docs/spec/fields/sealed.yaml, Rooted */
    cancelled: v.optional(v.array(cancelValidator())),
    /** docs/spec/runtime/limits/transactions.yaml, Guarded */
    /** docs/spec/runtime/meta.yaml, Nested */
    asked: v.optional(v.number()),
    loaded: loadedValidator(),
    /** docs/spec/files/storage.yaml, Replayed */
    files: v.optional(v.array(claimValidator())),
    /** docs/spec/fields/lineage.yaml, Inline */
    refiled: v.optional(refiledValidator()),
    /** docs/spec/sync/keys.yaml, Withheld; docs/spec/mutations/nested.yaml, Seated */
    enveloped: v.optional(v.array(envelopedValidator())),
    value: v.any(),
    refused: v.optional(v.string()),
    /** docs/spec/sync/peers.yaml, Housed */
    units: v.optional(v.array(roomUnitValidator())),
  });
export type Joined = Infer<ReturnType<typeof joinedValidator>>;
export const joinedCrossing = new Crossed(joinedValidator);

/** What a replicated mutation's transport answers: a record's replay, deferred or not, a nested
 * call's, or a forwarded call's value. */
export const transportedValidator = () => v.union(joinedValidator(), forwardedValidator());
export const transportedCrossing = new Crossed(transportedValidator);

export const forwardedValidator = () => v.object({ value: v.any() });
export type Forwarded = Infer<ReturnType<typeof forwardedValidator>>;

/** docs/spec/storage/outbox.md, Twice */
export const refusedValidator = () =>
  v.object({ refused: v.object({ message: v.string(), data: v.optional(v.any()) }) });

/** docs/spec/storage/outbox.md, Twice */
export const outcomeValidator = () => v.union(forwardedValidator(), refusedValidator());
export type ForwardOutcome = Infer<ReturnType<typeof outcomeValidator>>;

/** docs/spec/storage/outbox.md, Twice, Late */
export const keptValidator = () =>
  v.union(
    outcomeValidator(),
    v.object({ reclaimed: v.literal(true) }),
    /** docs/spec/sync/reset.md, Pushed */
    v.object({ moved: v.literal(true) }),
  );
export type Kept = Infer<ReturnType<typeof keptValidator>>;
export const keptCrossing = new Crossed(keptValidator);

/** {@link ForwardLaw} */
export const mutationTransportValidator = () =>
  v.union(
    v.object({ join: joinValidator() }),
    /** {@link ForwardLaw}; docs/spec/storage/outbox.md, Twice */
    v.object({
      forward: v.object({
        replicaId: v.string(),
        mutationId: v.string(),
        /** docs/spec/fields/base.yaml, Restart */
        crossed: v.boolean(),
        next: v.optional(v.number()),
        /** docs/spec/sync/reset.md, Pushed */
        epoch: v.union(v.string(), v.null()),
        /** docs/spec/errors/codes.yaml, Forged */
        token: v.string(),
      }),
    }),
  );
export const mutationTransportCrossing = new Crossed(mutationTransportValidator);

/** {@link Claim} */
export const enveloped = (replicaId: string, pushed: Pushed): Envelope => ({
  replicaId,
  mutationId: pushed.counter,
  randomSeed: new TextEncoder().encode(pushed.randomSeed).slice().buffer,
  inserts: pushed.inserts,
});
