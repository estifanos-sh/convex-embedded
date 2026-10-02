import { ConvexError } from "convex/values";

import { FieldEngine } from "../../../src/component/merge/engine";
import { commit, materialize } from "../../../src/component/protocol";
import { create as revisionCreate, restore as revisionRestore } from "../../../src/component/rev";
import { bytesHash } from "../../../src/lib/hash";
import { EmbeddedError } from "../../../src/lib/error";
import { Update } from "../../../src/merge/frame";
import { ADMISSION_CODES, Refusal } from "../../../src/merge/refusal";
import { hex, unhex } from "../../../src/merge/identity";
import { commitContext, commitRequest, type CommitEffect } from "../commit";
import { database } from "../database";
import * as fn from "../registered";
import { at, first, text } from "../value";
import { finalLineage, relineage } from "./lineage";

/**
 * The hosted ingest paths — structural commit, fold import, checkpoint import, and restore — each
 * judging one attempt after an admitted prefix, and reporting whether it admitted, refused or
 * deferred it, the typed code of a refusal, and the field before and after.
 *
 * The hosted intent path takes no attempt: an intent is derived from a count, set, splice, or
 * initialize the server itself performs, never from a group a replica sends.
 */

export type Kind = "doc" | "text" | "count" | "set";
export type Production = {
  readonly field: Kind;
  readonly accepted: readonly string[];
  readonly attempt: readonly string[];
};
/** `deferred` is a hosted rebase: the group waits for history the deployment has not applied. */
type Admission = "admitted" | "deferred" | "refused";
export type Outcome = {
  readonly admission: Admission;
  readonly before: unknown;
  readonly after: unknown;
  /** The typed code a refusing path reported, where the path reports one. */
  readonly code?: string;
  /** What `inert` lists after the attempt, where the path holds the engine that answers it. */
  readonly inert?: readonly string[];
  /** The field reopened from exactly what it holds, where the path can reopen one. */
  readonly reopened?: unknown;
};

const bytes = (frames: readonly string[]): Uint8Array[] => frames.map(unhex);

/** Frames joined as a checkpoint: each preceded by its length. */
const container = (frames: readonly Uint8Array[]): Uint8Array<ArrayBuffer> => {
  const out = new Uint8Array(frames.reduce((total, frame) => total + 4 + frame.length, 0));
  let at = 0;
  for (const frame of frames) {
    new DataView(out.buffer).setUint32(at, frame.length, false);
    out.set(frame, at + 4);
    at += 4 + frame.length;
  }
  return out;
};

export const update = (frames: readonly Uint8Array[]): ArrayBuffer =>
  (frames.length === 1 ? first(frames).slice() : container(frames)).buffer;

/** The frame carried into `epoch`, or unchanged when it is not a frame a restore could rekey. */
const rekeyed = (frame: Uint8Array, epoch: bigint): Uint8Array => {
  try {
    return Update.decode(frame).rekey(epoch);
  } catch {
    return frame;
  }
};

const settled = (error: unknown): Admission =>
  error instanceof ConvexError && at(error.data, "code") === "EMBEDDED_REBASE"
    ? "deferred"
    : "refused";

/** The code a refusal carries: a component's or a device's rejection, or a `Refusal`'s. */
export const code = (error: unknown): string | undefined => {
  if (error instanceof EmbeddedError) return error.refusal;
  if (error instanceof ConvexError) {
    const refusal = at(error.data, "refusal");
    return typeof refusal === "string" ? refusal : undefined;
  }
  return error instanceof Refusal ? error.code : undefined;
};

const readable = (
  read: () => unknown,
): { value: unknown } | { error: string; code: string | undefined } => {
  try {
    return { value: read() };
  } catch (error) {
    return { error: String(error), code: code(error) };
  }
};

async function structuralEffect(frame: Uint8Array, kind: Kind, index: number) {
  const payload = frame.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: `effect:${index}`,
    actorId: hex(frame.subarray(4, 20)),
    table: "documents",
    rowId: "documents:1",
    field: "body",
    kind,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  } satisfies CommitEffect;
}

const rows = [{ table: "documents", rowId: "documents:1", fields: ["body"] }];

/** The canonical lineage of the hosted field the structural and restore paths push into. */
const HOSTED = await finalLineage("documents", "documents:1", "body");

/** A prefix and an attempt pushed through the real structural commit. */
async function pushed(
  store: ReturnType<typeof database>,
  { field, accepted, attempt }: Production,
) {
  const ctx = commitContext(store);
  const shifted = carried({ field, accepted, attempt }, HOSTED);
  let sequence = 0;
  for (const frame of shifted.accepted) {
    sequence += 1;
    const effect = await structuralEffect(frame, field, sequence);
    try {
      await store.transaction(() =>
        fn.invoke(commit, ctx, { request: commitRequest([effect], [], sequence) }),
      );
    } catch (error) {
      return `accepted prefix refused: ${String(error)}`;
    }
  }
  const before = await read(store);
  if ("error" in before) return `accepted prefix unreadable: ${before.error}`;
  sequence += 1;
  const sent = shifted.attempt;
  const effects = await Promise.all(
    sent.map((frame, index) => structuralEffect(frame, field, sequence * 100 + index)),
  );
  let refusal: string | undefined;
  const admission = await store
    .transaction(() => fn.invoke(commit, ctx, { request: commitRequest(effects, [], sequence) }))
    .then(
      (): Admission => "admitted",
      (error: unknown) => {
        refusal = code(error);
        return settled(error);
      },
    );
  const after = await read(store);
  if ("error" in after) return `field unreadable after the attempt: ${after.error}`;
  const outcome: Outcome = { admission, before: before.value, after: after.value, code: refusal };
  return { outcome, carried: [...shifted.accepted, ...sent] };
}

/**
 * The frames carried to epoch zero, where a fresh hosted or device field opens, as a restore
 * would carry them, and from the unscoped field they were drawn in to `lineage`, the field the
 * path delivers them to; a frame too short to name an epoch travels as it is, and a frame
 * authored for another field keeps naming it.
 */
export function carried(
  { accepted, attempt }: Production,
  lineage: Uint8Array,
): {
  accepted: Uint8Array[];
  attempt: Uint8Array[];
} {
  const epoch = (frame: Uint8Array) =>
    new DataView(frame.buffer, frame.byteOffset).getBigUint64(28);
  const base = accepted.length > 0 ? epoch(unhex(first(accepted))) : 1n;
  const shift = (frame: Uint8Array) =>
    frame.length >= 36 ? relineage(rekeyed(frame, epoch(frame) - base), lineage) : frame;
  return { accepted: bytes(accepted).map(shift), attempt: bytes(attempt).map(shift) };
}

const read = async (store: ReturnType<typeof database>) =>
  await fn.invoke(materialize, { db: store.db }, { rows }).then(
    (values) => ({ value: values }),
    (error: unknown) => ({ error: String(error) }),
  );

export type Path = {
  readonly name: string;
  readonly run: (production: Production) => Promise<Outcome | string>;
};

/** The epoch a field holding these frames is at: its first frame's. */
const fieldEpoch = ({ accepted, attempt }: Production): bigint => {
  const frame = unhex(first([...accepted, ...attempt]));
  return frame.length >= 36 ? new DataView(frame.buffer, frame.byteOffset).getBigUint64(28) : 0n;
};

export const hostedPaths: readonly Path[] = [
  {
    name: "structural",
    async run(production) {
      const result = await pushed(database({}), production);
      return typeof result === "string" ? result : result.outcome;
    },
  },
  {
    name: "import",
    async run(production) {
      const { field, accepted, attempt } = production;
      const engine = new FieldEngine(fieldEpoch(production));
      if (accepted.length > 0) engine.import(update(bytes(accepted)), field);
      const before = readable(() => engine.materialize(field));
      if ("error" in before) return `accepted prefix unreadable: ${before.error}`;
      const admitted = readable(() => engine.import(update(bytes(attempt)), field));
      const after = readable(() => engine.materialize(field));
      if ("error" in after) return `field unreadable after the attempt: ${after.error}`;
      return {
        admission: "error" in admitted ? "refused" : "admitted",
        before: before.value,
        after: after.value,
        code: "error" in admitted ? admitted.code : undefined,
        inert: engine.inert(field).map(({ reason }) => reason),
      };
    },
  },
  {
    name: "checkpoint",
    async run(production) {
      const { field, accepted, attempt } = production;
      const engine = new FieldEngine(fieldEpoch(production));
      if (accepted.length > 0)
        engine.importCheckpoint(container(bytes(accepted)).buffer, undefined);
      const before = readable(() => engine.materialize(field));
      if ("error" in before) return `accepted prefix unreadable: ${before.error}`;
      const admitted = readable(() =>
        engine.importCheckpoint(container(bytes(attempt)).buffer, undefined),
      );
      const after = readable(() => engine.materialize(field));
      if ("error" in after) return `field unreadable after the attempt: ${after.error}`;
      return {
        admission: "error" in admitted ? "refused" : "admitted",
        before: before.value,
        after: after.value,
        code: "error" in admitted ? admitted.code : undefined,
        inert: engine.inert(field).map(({ reason }) => reason),
      };
    },
  },
  {
    name: "restore",
    /**
     * A restore republishes only history this field admitted. A savepoint the component folds
     * restores to exactly the live value; a carried snapshot restores only if every frame in it
     * was admitted, and is otherwise refused without changing the field.
     */
    async run(production) {
      const store = database({});
      const result = await pushed(store, production);
      if (typeof result === "string") return result;
      const { outcome, carried } = result;
      const restore = async (snapshots?: readonly Uint8Array[]) => {
        const snapshot = snapshots === undefined ? undefined : container(snapshots);
        const revision = await fn.invoke(
          revisionCreate,
          { db: store.db, scheduler: { runAfter: async () => undefined } },
          {
            table: "documents",
            rowId: "documents:1",
            deleted: false,
            ...(snapshot === undefined
              ? {}
              : {
                  snapshots: [
                    {
                      field: "body",
                      kind: production.field,
                      bytes: snapshot.buffer,
                      hash: await bytesHash(snapshot),
                    },
                  ],
                }),
          },
        );
        return await store
          .transaction(() =>
            fn.invoke(
              revisionRestore,
              { db: store.db, scheduler: { runAfter: async () => undefined } },
              { table: "documents", rowId: "documents:1", revId: text(at(revision, "revId")) },
            ),
          )
          .then(
            () => undefined,
            (error: unknown) => code(error) ?? String(error),
          );
      };
      const live = await read(store);
      if ("error" in live) return `field unreadable before restore: ${live.error}`;
      const folded = await restore();
      if (folded !== undefined) return `a folded savepoint was refused: ${folded}`;
      const restored = await read(store);
      if (JSON.stringify(restored) !== JSON.stringify(live)) return "restore changed the value";
      if (outcome.admission !== "admitted" && carried.length > 0) {
        const refused = await restore(carried);
        if (refused === undefined) return "a carried snapshot of unadmitted frames restored";
        if (!ADMISSION_CODES.some((known) => known === refused))
          return `a carried snapshot was refused untyped: ${refused}`;
        if (JSON.stringify(await read(store)) !== JSON.stringify(live))
          return "a refused carried snapshot changed the field";
      }
      return outcome;
    },
  },
];
