import type {
  ActionBuilder,
  DataModelFromSchemaDefinition,
  GenericMutationCtx,
  GenericQueryCtx,
  MutationBuilder,
  QueryBuilder,
} from "convex/server";
import {
  internalActionGeneric,
  internalMutationGeneric,
  internalQueryGeneric,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { paginator } from "convex-helpers/server/pagination";
import { ConvexError, getDocumentSize, v } from "convex/values";
import type { Infer, Value } from "convex/values";

import {
  appliedSettlementInputValidator,
  authoritativeChange,
  changeInputValidator,
  crdtCheckpointManifestValidator,
  crdtEffectValidator,
  failureSettlementInputValidator,
  fileInputValidator,
  insertRefValidator,
  pullChangeValidator,
  pullCrdtValidator,
  readWitnessValidator,
  revisionCheckpointValidator,
  revisionInputValidator,
  revisionKey,
  rowInputValidator,
  settlementValidator,
} from "./model";
import { inlineBlobInsert } from "./blob";
import schema, { storedRuntimeValidator } from "./schema";
import { read as readTime } from "./time";
import { bytesHash, hashDocument, hashValue } from "../lib/hash";
import {
  EMBEDDED_PROTOCOL_MISMATCH,
  CURRENT_WIRE_CONTRACT_ID,
  isWireContractId,
} from "../contract/wire";
import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../contract/generated";
import { internal } from "./_generated/api";
import { clockDecode, clockEncode, decodeUpdate, FieldEngine } from "./merge/engine";
import { placeUpdate } from "./merge/context";
import { checkpointRemove, fieldStateFold, readyCheckpointRead } from "./merge/field";
import { lineageEnsure, lineageRead } from "./merge/lineage";
import { assertReplicaId, MAX_SETTLEMENT_PRUNE, settlementsPrune } from "./settlement";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type MutationCtx = GenericMutationCtx<DataModel>;
type QueryCtx = GenericQueryCtx<DataModel>;
type CrdtField = DataModel["fields"]["document"];
type CrdtPayload = DataModel["effects"]["document"];

type PriorMutationIdentity = {
  fingerprint: string;
  logicalFingerprint: string;
  replayId: string;
  outcome: "applied" | "conflict" | "rejected" | "rebase";
};

type CurrentMutationIdentity = {
  fingerprint: string;
  logicalFingerprint: string;
  mutationId: string;
  replayId: string;
};

type ReplayCrdtIdentity = {
  effectId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  hash: string;
};

type SettledCrdtIdentity = {
  effectId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  hash: string;
  cursor: string;
};

const mutation = mutationGeneric as MutationBuilder<DataModel, "public">;
const query = queryGeneric as QueryBuilder<DataModel, "public">;
const internalMutation = internalMutationGeneric as MutationBuilder<DataModel, "internal">;
const internalQuery = internalQueryGeneric as QueryBuilder<DataModel, "internal">;
const internalAction = internalActionGeneric as ActionBuilder<DataModel, "internal">;

/**
 * A cursor on the wire is the effect's commit timestamp spelled as a fixed-width decimal, so the
 * strings a replica holds order the way the timestamps do.
 */
const CURSOR_DIGITS = 20;
const cursorWire = (cursor: bigint): string => cursor.toString().padStart(CURSOR_DIGITS, "0");
const cursorParse = (cursor: string): bigint => {
  if (!/^[0-9]{20}$/.test(cursor)) throw new Error("CRDT cursor is not a commit timestamp.");
  return BigInt(cursor);
};
/** Every group placed at a multiple of this height asks the deployment to fold the field. */
const FOLD_EVERY_HEIGHT = 16n;
const MAX_WITNESS_TAIL = 256;
const MAX_CHANGES = 1_024;
const MAX_FILES = 1_024;
const MAX_ROWS = 1_024;
const MAX_CRDT_PAYLOAD_BYTES = 1_048_576;
const MAX_PULL_CRDT_PAYLOADS = 512;
const MAX_PULL_CHECKPOINT_CHUNKS = 16;
const MAX_CRDT_FIELDS_PER_ROW = 64;
const SEED_ACTOR = "73656564000000000000000000000001";
const MAX_MATERIALIZE_ROWS = 128;
const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
const CONVEX_TRANSACTION_BYTES = 16 * 1024 * 1024;
const CRDT_SOURCE_BYTES = (CONVEX_TRANSACTION_BYTES * 3) / 4;
const CRDT_EFFECT_ACCOUNTING_BYTES = 1024;
const CONVEX_ARRAY_ELEMENTS = 8192;
const MAX_CRDT_WITNESSES = CONVEX_ARRAY_ELEMENTS;
const MAX_MATERIALIZE_EFFECTS = Math.min(
  CRDT_SOURCE_BYTES / CRDT_EFFECT_ACCOUNTING_BYTES,
  CONVEX_ARRAY_ELEMENTS - 1,
);
const MAX_MATERIALIZE_BYTES = CRDT_SOURCE_BYTES;
const MAX_REPLAY_REVISION_CHECKPOINTS = 128;
const MAX_REPLAY_REVISION_FIELDS = 1_024;
const MAX_REPLAY_REVISION_BYTES = 1_048_576;
function mutationIdentityMatches(
  prior: PriorMutationIdentity,
  current: CurrentMutationIdentity,
): boolean {
  return prior.logicalFingerprint === current.logicalFingerprint;
}

function mutationReplayMatches(
  prior: PriorMutationIdentity,
  current: CurrentMutationIdentity,
): boolean {
  if (prior.logicalFingerprint !== current.logicalFingerprint) return false;
  return prior.fingerprint === current.fingerprint || prior.outcome === "applied";
}

function mutationReplaySettlement<Settlement extends { outcome: string; crdt: unknown[] }>(
  settlement: Settlement,
  current: readonly unknown[],
): Settlement {
  const acknowledgements = settlement.crdt as SettledCrdtIdentity[];
  const effects = current as ReplayCrdtIdentity[];
  const sameEffect = (acknowledgement: SettledCrdtIdentity, effect: ReplayCrdtIdentity) => {
    if (
      typeof effect.effectId === "string" &&
      typeof effect.hash === "string" &&
      typeof acknowledgement.effectId === "string" &&
      typeof acknowledgement.hash === "string"
    ) {
      return acknowledgement.effectId === effect.effectId && acknowledgement.hash === effect.hash;
    }
    return false;
  };
  if (
    settlement.outcome !== "applied" ||
    acknowledgements.length !== effects.length ||
    !acknowledgements.every((acknowledgement, index) => {
      const effect = effects[index];
      return (
        effect !== undefined &&
        acknowledgement.table === effect.table &&
        acknowledgement.field === effect.field &&
        acknowledgement.kind === effect.kind &&
        sameEffect(acknowledgement, effect)
      );
    })
  ) {
    return settlement;
  }
  return {
    ...settlement,
    crdt: acknowledgements.map((acknowledgement, index) => ({
      ...acknowledgement,
      rowId: effects[index]!.rowId,
    })),
  } as Settlement;
}

const runtimeValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
});
const witnessValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  epoch: v.number(),
  cursor: v.optional(v.string()),
  genesis: v.boolean(),
});
const commitFields = {
  replicaId: v.string(),
  commitSeq: v.int64(),
  consumedSeq: v.int64(),
  replayId: v.string(),
  fingerprint: v.string(),
  logicalFingerprint: v.string(),
  runtime: runtimeValidator,
  identity: v.optional(v.string()),
};
const correctionTargetValidator = v.object({ table: v.string(), rowId: v.string() });
const verificationValidator = v.union(
  v.object({ kind: v.literal("ready"), witnesses: v.array(witnessValidator) }),
  v.object({
    kind: v.literal("conflict"),
    targets: v.array(correctionTargetValidator),
    reason: v.optional(v.string()),
  }),
  v.object({ kind: v.literal("unsupported") }),
);
const commitRequestValidator = v.union(
  v.object({
    ...commitFields,
    kind: v.literal("apply"),
    verification: verificationValidator,
    settlement: appliedSettlementInputValidator,
    changes: v.array(changeInputValidator),
    crdt: v.array(crdtEffectValidator),
    files: v.array(fileInputValidator),
  }),
  v.object({
    ...commitFields,
    kind: v.literal("failure"),
    settlement: failureSettlementInputValidator,
    changes: v.array(changeInputValidator),
    revisions: v.array(revisionInputValidator),
  }),
);
export const commit = mutation({
  args: { request: commitRequestValidator },
  returns: settlementValidator,
  handler: async (ctx, args) => {
    const request = args.request;
    if (request.changes.length > MAX_CHANGES) {
      throw new Error(`Embedded commit accepts at most ${MAX_CHANGES} row changes.`);
    }
    if (request.kind === "apply" && request.files.length > MAX_FILES) {
      throw new Error(`Embedded commit accepts at most ${MAX_FILES} file changes.`);
    }
    if (request.kind === "apply") {
      if (request.crdt.length > MAX_VERIFY_EFFECTS)
        throw new Error("Embedded commit carries too many CRDT effects.");
      let bytes = 0;
      const ids = new Set<string>();
      const fields = new Set<string>();
      const actors = new Set<string>();
      for (const effect of request.crdt) {
        if (ids.has(effect.effectId))
          throw new Error("Embedded commit carries a duplicate CRDT effect ID.");
        ids.add(effect.effectId);
        fields.add(`${effect.table}\u0000${effect.rowId}\u0000${effect.field}`);
        actors.add(effect.actorId);
        bytes += effect.payload.byteLength;
      }
      if (
        bytes > MAX_CRDT_PAYLOAD_BYTES ||
        fields.size > MAX_MATERIALIZE_FIELDS ||
        actors.size > MAX_MATERIALIZE_FIELDS
      ) {
        throw new Error("Embedded commit exceeds its CRDT payload, field, or actor bounds.");
      }
    }

    const [, replayPrior, logicalPrior] = await Promise.all([
      replicaProgress(
        ctx,
        request.identity,
        request.replicaId,
        request.commitSeq,
        request.consumedSeq,
      ),
      mutationReplayRead(ctx, request.identity, request.replayId),
      mutationLogicalRead(ctx, request.identity, request.settlement.mutationId),
    ]);
    if (replayPrior) {
      if (
        !mutationReplayMatches(
          {
            fingerprint: replayPrior.fingerprint,
            logicalFingerprint: replayPrior.logicalFingerprint,
            replayId: replayPrior.replayId,
            outcome: replayPrior.settlement.outcome,
          },
          {
            fingerprint: request.fingerprint,
            logicalFingerprint: request.logicalFingerprint,
            mutationId: request.settlement.mutationId,
            replayId: request.replayId,
          },
        )
      ) {
        mutationIdReuse(replayPrior.settlement.outcome);
      }
      const settlement =
        request.kind === "apply"
          ? mutationReplaySettlement(replayPrior.settlement, request.crdt)
          : replayPrior.settlement;
      throw new ConvexError({
        code: "EMBEDDED_DUPLICATE",
        message: "Mutation was already applied.",
        settlement,
      });
    }

    if (logicalPrior) {
      if (
        !mutationIdentityMatches(
          {
            fingerprint: logicalPrior.fingerprint,
            logicalFingerprint: logicalPrior.logicalFingerprint,
            replayId: logicalPrior.replayId,
            outcome: logicalPrior.settlement.outcome,
          },
          {
            fingerprint: request.fingerprint,
            logicalFingerprint: request.logicalFingerprint,
            mutationId: request.settlement.mutationId,
            replayId: request.replayId,
          },
        )
      ) {
        mutationIdReuse(logicalPrior.settlement.outcome);
      }
      if (logicalPrior.settlement.outcome === "applied") {
        const settlement =
          request.kind === "apply"
            ? mutationReplaySettlement(logicalPrior.settlement, request.crdt)
            : logicalPrior.settlement;
        throw new ConvexError({
          code: "EMBEDDED_DUPLICATE",
          message: "Mutation was already applied.",
          settlement,
        });
      }
    }

    if (request.kind === "apply") {
      if (request.verification.kind === "unsupported") {
        throw new ConvexError({
          code: "EMBEDDED_UNSUPPORTED_WITNESS",
          message: "The carried range witness cannot be reproduced by the current server.",
        });
      }
      if (request.verification.kind === "conflict") {
        throw new ConvexError({
          code: "EMBEDDED_CONFLICT",
          message: "An authoritative plain read changed after the local mutation ran.",
          targets: request.verification.targets,
          ...(request.verification.reason === undefined
            ? {}
            : { reason: request.verification.reason }),
        });
      }
      await witnessAssert(
        ctx,
        new Set(request.kind === "apply" ? request.crdt.map((effect) => effect.actorId) : []),
        request.verification.witnesses,
        request.changes.map(({ table, rowId }) => ({ table, rowId })),
      );
    }

    if (request.kind === "apply") {
      await crdtDetach(ctx, request.changes);
      const engines = engineCache();
      const folds = new Map<
        string,
        { fieldId: DataModel["fields"]["document"]["_id"]; epoch: number }
      >();
      const ordinals = new Map<string, number>();
      for (const effect of request.crdt) {
        const fieldKey = `${effect.table}\u0000${effect.rowId}\u0000${effect.field}`;
        const ordinal = ordinals.get(fieldKey) ?? 0;
        ordinals.set(fieldKey, ordinal + 1);
        const written = await crdtWrite(
          ctx,
          effect,
          ordinal,
          engines,
          request.replayId,
          request.settlement,
          request.changes,
        );
        if (written.fold)
          folds.set(written.fieldId, { fieldId: written.fieldId, epoch: written.epoch });
      }
      for (const fold of folds.values()) {
        await ctx.scheduler.runAfter(0, internal.protocol.fold, fold);
      }
      await fileWrite(ctx, request.files);
    } else {
      await stagedEffectsDelete(ctx, request.replayId);
    }
    const revisions =
      request.kind === "failure"
        ? await revisionWrite(ctx, request.settlement, request.revisions)
        : [];
    const settlement = {
      ...request.settlement,
      revisions: [...request.settlement.revisions, ...revisions],
      crdt:
        request.kind === "apply"
          ? request.crdt.map(({ effectId, table, rowId, field, kind, hash }) => ({
              effectId,
              table,
              rowId,
              field,
              kind,
              hash,
            }))
          : [],
      authoritative: request.changes.map(authoritativeChange),
    };
    if (settlement.outcome === "rebase") return settlement;
    await ctx.db.insert("mutations", {
      replicaId: request.replicaId,
      commitSeq: request.commitSeq,
      mutationId: settlement.mutationId,
      replayId: request.replayId,
      fingerprint: request.fingerprint,
      logicalFingerprint: request.logicalFingerprint,
      settlement,
      ...(request.identity === undefined ? {} : { identity: request.identity }),
    });
    return settlement;
  },
});

async function witnessAssert(
  ctx: MutationCtx,
  authors: Set<string>,
  witnesses: Array<{
    table: string;
    rowId: string;
    field: string;
    epoch: number;
    cursor?: string;
    genesis: boolean;
  }>,
  correctionTargets: Array<{ table: string; rowId: string }>,
): Promise<void> {
  if (witnesses.length > MAX_CRDT_WITNESSES) {
    throw new Error(
      `Embedded commit accepts at most ${MAX_CRDT_WITNESSES} CRDT witnesses; this mutation read ` +
        `${witnesses.length} collaborative fields, so read fewer per mutation or split it.`,
    );
  }
  const seen = new Set<string>();
  const targets = new Map<string, { table: string; rowId: string }>();
  for (const witness of witnesses) {
    const key = `${witness.table}\u0000${witness.rowId}\u0000${witness.field}`;
    if (seen.has(key)) throw new Error("Embedded commit carries a duplicate CRDT witness.");
    seen.add(key);
    const current = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", witness.table).eq("rowId", witness.rowId).eq("field", witness.field),
      )
      .unique();
    const active = current && !current.detached ? current : null;
    const matches = active
      ? active.epoch === witness.epoch && (await witnessHolds(ctx, active, witness.cursor, authors))
      : witness.genesis;
    if (!matches) {
      targets.set(`${witness.table}\u0000${witness.rowId}`, {
        table: witness.table,
        rowId: witness.rowId,
      });
    }
  }
  if (targets.size > 0) {
    throw new ConvexError({
      code: "EMBEDDED_REBASE",
      message: "An authoritative CRDT dependency advanced after the local mutation ran.",
      targets: correctionTargets,
    });
  }
}

async function witnessHolds(
  ctx: MutationCtx,
  field: CrdtField,
  cursor: string | undefined,
  authors: Set<string>,
): Promise<boolean> {
  const latest = await latestCursorRead(ctx, field);
  const floor = cursor === undefined ? undefined : cursorParse(cursor);
  if (latest === floor) return true;
  const tail = await effectTailRead(ctx, field, floor, MAX_WITNESS_TAIL + 1);
  if (tail.length > MAX_WITNESS_TAIL) return false;
  return tail.every((effect) => effect.actorId === SEED_ACTOR || authors.has(effect.actorId));
}

async function fileWrite(
  ctx: MutationCtx,
  files: Array<{ storageId: string; delta: number }>,
): Promise<void> {
  const seen = new Set<string>();
  for (const file of files) {
    if (file.storageId.length === 0 || !Number.isSafeInteger(file.delta) || file.delta === 0) {
      throw new Error("File changes require a storage ID and a non-zero safe-integer delta.");
    }
    if (seen.has(file.storageId)) {
      throw new Error("File changes must contain at most one delta per storage ID.");
    }
    seen.add(file.storageId);
  }

  for (const file of files) {
    const current = await ctx.db
      .query("files")
      .withIndex("by_storageid", (q) => q.eq("storageId", file.storageId))
      .unique();
    const references = (current?.references ?? 0) + file.delta;
    if (!Number.isSafeInteger(references) || references < 0) {
      throw new Error("File reference accounting would become negative or exceed safe bounds.");
    }
    if (current) {
      await ctx.db.patch("files", current._id, {
        references,
        version: current.version + 1,
        updatedAt: readTime(),
      });
    } else {
      await ctx.db.insert("files", {
        storageId: file.storageId,
        references,
        version: 1,
        updatedAt: readTime(),
      });
    }
  }
}

async function revisionWrite(
  ctx: MutationCtx,
  settlement: {
    mutationId: string;
    outcome: "applied" | "conflict" | "rejected" | "rebase";
  },
  revisions: Array<
    | { content: "value"; table: string; rowId: string; value: unknown }
    | { content: "deleted"; table: string; rowId: string }
  >,
): Promise<Array<{ table: string; rowId: string; revId: string }>> {
  if (revisions.length === 0) return [];
  if (settlement.outcome !== "conflict" && settlement.outcome !== "rejected") {
    throw new Error("Only conflict or rejection settlements may retain revisions.");
  }
  const groupId = crypto.randomUUID();
  const createdAt = readTime();
  const retained: Array<{ table: string; rowId: string; revId: string }> = [];
  for (const revision of revisions) {
    const deleted = revision.content === "deleted";
    const fingerprint = await hashValue({
      deleted,
      value: revision.content === "value" ? revision.value : null,
      crdt: [],
    });
    const existing = (
      await ctx.db
        .query("revisions")
        .withIndex("by_table_and_rowid_and_fingerprint", (q) =>
          q.eq("table", revision.table).eq("rowId", revision.rowId).eq("fingerprint", fingerprint),
        )
        .take(1)
    )[0];
    if (existing) {
      retained.push({ table: revision.table, rowId: revision.rowId, revId: existing.revId });
      continue;
    }
    const revId = crypto.randomUUID();
    await ctx.db.insert("revisions", {
      key: revisionKey(createdAt, revId),
      revId,
      groupId,
      table: revision.table,
      rowId: revision.rowId,
      origin: settlement.outcome,
      status: "retained",
      ...(revision.content === "value" ? { value: revision.value } : {}),
      deleted,
      fingerprint,
      createdAt,
    });
    retained.push({ table: revision.table, rowId: revision.rowId, revId });
  }
  return retained;
}

const REPLAY_SWEEP_SLICE = 8;

export const replayWrite = mutation({
  args: {
    tokenHash: v.string(),
    kind: v.literal("push"),
    replicaId: v.string(),
    commitSeq: v.int64(),
    consumedSeq: v.int64(),
    identity: v.optional(v.string()),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: v.string(),
    logicalFingerprint: v.string(),
    resultHash: v.string(),
    mutationTime: v.number(),
    randomSeed: v.string(),
    reads: v.array(readWitnessValidator),
    inserts: v.array(insertRefValidator),
    schedules: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
    uploads: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
    crdt: v.array(crdtEffectValidator),
    revisionCheckpoints: v.array(revisionCheckpointValidator),
    runtime: runtimeValidator,
    expiresAt: v.number(),
  },
  returns: v.union(settlementValidator, v.null()),
  handler: async (ctx, args) => {
    assertRuntime(args.runtime);
    const progress = replicaProgress(
      ctx,
      args.identity,
      args.replicaId,
      args.commitSeq,
      args.consumedSeq,
    );
    const effectIds = new Set<string>();
    let effectBytes = 0;
    const effectFields = new Set<string>();
    const effectActors = new Set<string>();
    for (const effect of args.crdt) {
      if (effectIds.has(effect.effectId))
        throw new Error("Replay carries a duplicate CRDT effect ID.");
      effectIds.add(effect.effectId);
      effectBytes += effect.payload.byteLength;
      effectFields.add(`${effect.table}\u0000${effect.rowId}\u0000${effect.field}`);
      effectActors.add(effect.actorId);
    }
    if (
      args.crdt.length > MAX_VERIFY_EFFECTS ||
      effectBytes > MAX_CRDT_PAYLOAD_BYTES ||
      effectFields.size > MAX_MATERIALIZE_FIELDS ||
      effectActors.size > MAX_MATERIALIZE_FIELDS
    )
      throw new Error("Replay exceeds its CRDT bounds.");
    const [, replaySettled, logicalSettled] = await Promise.all([
      progress,
      mutationReplayRead(ctx, args.identity, args.replayId),
      mutationLogicalRead(ctx, args.identity, args.mutationId),
    ]);
    if (replaySettled) {
      if (
        !mutationReplayMatches(
          {
            fingerprint: replaySettled.fingerprint,
            logicalFingerprint: replaySettled.logicalFingerprint,
            replayId: replaySettled.replayId,
            outcome: replaySettled.settlement.outcome,
          },
          {
            fingerprint: args.fingerprint,
            logicalFingerprint: args.logicalFingerprint,
            mutationId: args.mutationId,
            replayId: args.replayId,
          },
        )
      ) {
        mutationIdReuse(replaySettled.settlement.outcome);
      }
      return mutationReplaySettlement(replaySettled.settlement, args.crdt);
    }
    if (logicalSettled) {
      if (
        !mutationIdentityMatches(
          {
            fingerprint: logicalSettled.fingerprint,
            logicalFingerprint: logicalSettled.logicalFingerprint,
            replayId: logicalSettled.replayId,
            outcome: logicalSettled.settlement.outcome,
          },
          {
            fingerprint: args.fingerprint,
            logicalFingerprint: args.logicalFingerprint,
            mutationId: args.mutationId,
            replayId: args.replayId,
          },
        )
      ) {
        mutationIdReuse(logicalSettled.settlement.outcome);
      }
      if (logicalSettled.settlement.outcome === "applied") {
        return mutationReplaySettlement(logicalSettled.settlement, args.crdt);
      }
    }
    const prior = await ctx.db
      .query("replays")
      .withIndex("by_tokenhash", (q) => q.eq("tokenHash", args.tokenHash))
      .unique();
    if (prior) {
      if (prior.fingerprint !== args.fingerprint) {
        throw new ConvexError({
          code: "EMBEDDED_REPLAY_TOKEN_REUSE",
          message: "Replay token was reused for a different mutation.",
        });
      }
      return null;
    }
    const refs = args.crdt.map(
      ({ effectId, table, rowId, field, kind, hash, actorId, intent }) => ({
        effectId,
        table,
        rowId,
        field,
        kind,
        hash,
        actorId,
        intent,
      }),
    );
    const revisionCheckpoints = await revisionCheckpointsStage(
      ctx,
      args.replayId,
      args.revisionCheckpoints,
    );
    for (const effect of args.crdt) await stagedEffectWrite(ctx, args.replayId, effect);
    const { identity: _identity, ...replay } = args;
    await ctx.db.insert("replays", { ...replay, crdt: refs, revisionCheckpoints });
    return null;
  },
});

async function replayDelete(ctx: MutationCtx): Promise<void> {
  const now = readTime();
  const expired = await ctx.db
    .query("replays")
    .withIndex("by_expiresat", (q) => q.lt("expiresAt", now))
    .take(REPLAY_SWEEP_SLICE);
  for (const replay of expired) {
    await stagedEffectsDelete(ctx, replay.replayId);
    await revisionCheckpointsDelete(ctx, replay.revisionCheckpoints);
    await ctx.db.delete("replays", replay._id);
  }
}

async function stagedEffectsDelete(ctx: MutationCtx, replayId: string): Promise<void> {
  const staged = await ctx.db
    .query("effects")
    .withIndex("by_replayid_and_effectid", (q) => q.eq("replayId", replayId))
    .take(MAX_VERIFY_EFFECTS + 1);
  if (staged.length > MAX_VERIFY_EFFECTS)
    throw new Error("Replay has too many staged CRDT effects.");
  for (const effect of staged)
    if (effect.state === "staged") await ctx.db.delete("effects", effect._id);
}

type RevisionCheckpointInput = {
  ordinal: number;
  operation: "create" | "retain";
  table: string;
  rowId: string;
  snapshots: Array<{
    field: string;
    kind: "text" | "count" | "doc" | "set";
    bytes: ArrayBuffer;
    hash: string;
  }>;
};

function revisionCapturesRead(ctx: MutationCtx, captureId: string) {
  return ctx.db
    .query("captures")
    .withIndex("by_captureid", (q) => q.eq("captureId", captureId))
    .take(MAX_REPLAY_REVISION_FIELDS + 1);
}

async function revisionCheckpointsStage(
  ctx: MutationCtx,
  replayId: string,
  checkpoints: RevisionCheckpointInput[],
) {
  if (checkpoints.length > MAX_REPLAY_REVISION_CHECKPOINTS) {
    throw new Error("Replay has too many revision checkpoints.");
  }
  const ordinals = new Set<number>();
  let fields = 0;
  let bytes = 0;
  const references = [];
  for (const checkpoint of checkpoints) {
    if (ordinals.has(checkpoint.ordinal)) {
      throw new Error("Replay carries a duplicate revision checkpoint ordinal.");
    }
    ordinals.add(checkpoint.ordinal);
    fields += checkpoint.snapshots.length;
    if (fields > MAX_REPLAY_REVISION_FIELDS) {
      throw new Error("Replay has too many revision checkpoint fields.");
    }
    const captureId = `${replayId}:${checkpoint.ordinal}`;
    const staged = await revisionCapturesRead(ctx, captureId);
    if (staged.length > MAX_REPLAY_REVISION_FIELDS) {
      throw new Error("Revision checkpoint capture has too many fields.");
    }
    const prior = new Map(staged.map((entry) => [entry.field, entry]));
    const snapshotFields = new Set<string>();
    const snapshots = [];
    for (const snapshot of checkpoint.snapshots) {
      if (snapshotFields.has(snapshot.field)) {
        throw new Error("Replay carries a duplicate revision checkpoint field.");
      }
      snapshotFields.add(snapshot.field);
      bytes += snapshot.bytes.byteLength;
      if (bytes > MAX_REPLAY_REVISION_BYTES) {
        throw new Error("Replay exceeds its revision checkpoint byte bound.");
      }
      if ((await bytesHash(snapshot.bytes)) !== snapshot.hash) {
        throw new Error("Revision checkpoint hash does not match its causal bytes.");
      }
      const blobId = await revisionBlobWrite(ctx, snapshot.bytes, snapshot.hash);
      const existing = prior.get(snapshot.field);
      if (
        existing &&
        (existing.table !== checkpoint.table ||
          existing.rowId !== checkpoint.rowId ||
          existing.kind !== snapshot.kind ||
          existing.blobId !== blobId)
      ) {
        throw new Error("Revision checkpoint capture changed.");
      }
      if (!existing) {
        await ctx.db.insert("captures", {
          captureId,
          table: checkpoint.table,
          rowId: checkpoint.rowId,
          field: snapshot.field,
          kind: snapshot.kind,
          blobId,
          createdAt: readTime(),
        });
      }
      snapshots.push({ field: snapshot.field, kind: snapshot.kind, hash: snapshot.hash });
    }
    if (prior.size > 0 && prior.size !== snapshots.length) {
      throw new Error("Revision checkpoint capture changed.");
    }
    references.push({
      captureId,
      ordinal: checkpoint.ordinal,
      operation: checkpoint.operation,
      table: checkpoint.table,
      rowId: checkpoint.rowId,
      snapshots,
    });
  }
  return references;
}

async function revisionCheckpointsRead(
  ctx: MutationCtx,
  checkpoints: DataModel["replays"]["document"]["revisionCheckpoints"],
) {
  return await Promise.all(
    checkpoints.map(async (checkpoint) => {
      const staged = await revisionCapturesRead(ctx, checkpoint.captureId);
      if (staged.length !== checkpoint.snapshots.length) {
        throw new Error("Revision checkpoint capture is missing or changed.");
      }
      const byField = new Map(staged.map((entry) => [entry.field, entry]));
      const snapshots = await Promise.all(
        checkpoint.snapshots.map(async (snapshot) => {
          const entry = byField.get(snapshot.field);
          if (
            !entry ||
            entry.table !== checkpoint.table ||
            entry.rowId !== checkpoint.rowId ||
            entry.kind !== snapshot.kind
          ) {
            throw new Error("Revision checkpoint capture is missing or changed.");
          }
          const bytes = await revisionBlobRead(ctx, entry.blobId, snapshot.hash);
          return { ...snapshot, bytes };
        }),
      );
      return {
        ordinal: checkpoint.ordinal,
        operation: checkpoint.operation,
        table: checkpoint.table,
        rowId: checkpoint.rowId,
        snapshots,
      };
    }),
  );
}

async function revisionCheckpointsDelete(
  ctx: MutationCtx,
  checkpoints: DataModel["replays"]["document"]["revisionCheckpoints"],
): Promise<void> {
  for (const checkpoint of checkpoints) {
    const staged = await revisionCapturesRead(ctx, checkpoint.captureId);
    if (staged.length > MAX_REPLAY_REVISION_FIELDS) {
      throw new Error("Revision checkpoint capture has too many fields.");
    }
    for (const entry of staged) {
      await ctx.db.delete("captures", entry._id);
      await revisionBlobDeleteIfUnreferenced(ctx, entry.blobId);
    }
  }
}

async function revisionBlobWrite(ctx: MutationCtx, bytes: ArrayBuffer, hash: string) {
  const prior = await ctx.db
    .query("blobs")
    .withIndex("by_hash", (q) => q.eq("hash", hash))
    .unique();
  if (prior) {
    if (prior.state !== "ready" || prior.bytes !== bytes.byteLength || prior.chunks !== 1) {
      throw new Error("Revision checkpoint blob changed.");
    }
    return prior._id;
  }
  return await inlineBlobInsert(ctx, bytes, hash);
}

async function revisionBlobRead(
  ctx: MutationCtx,
  blobId: DataModel["blobs"]["document"]["_id"],
  hash: string,
) {
  const blob = await ctx.db.get("blobs", blobId);
  if (!blob || blob.state !== "ready" || blob.hash !== hash || blob.chunks !== 1) {
    throw new Error("Revision checkpoint blob is unavailable.");
  }
  const chunks = await ctx.db
    .query("chunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
    .take(2);
  if (
    chunks.length !== 1 ||
    chunks[0].ordinal !== 0 ||
    chunks[0].hash !== hash ||
    chunks[0].bytes.byteLength !== blob.bytes ||
    (await bytesHash(chunks[0].bytes)) !== hash
  ) {
    throw new Error("Revision checkpoint blob is corrupt.");
  }
  return chunks[0].bytes;
}

async function revisionBlobDeleteIfUnreferenced(
  ctx: MutationCtx,
  blobId: DataModel["blobs"]["document"]["_id"],
): Promise<void> {
  const [checkpoint, revision, staging] = await Promise.all([
    ctx.db
      .query("checkpoints")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .first(),
    ctx.db
      .query("snapshots")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .first(),
    ctx.db
      .query("captures")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .first(),
  ]);
  if (checkpoint || revision || staging) return;
  const blob = await ctx.db.get("blobs", blobId);
  if (!blob) return;
  const chunks = await ctx.db
    .query("chunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
    .take(blob.chunks + 1);
  if (chunks.length !== blob.chunks) throw new Error("Revision checkpoint blob is corrupt.");
  for (const chunk of chunks) await ctx.db.delete("chunks", chunk._id);
  await ctx.db.delete("blobs", blobId);
}

export const replayConsume = mutation({
  args: {
    requestId: v.string(),
    functionName: v.string(),
  },
  returns: v.union(
    v.object({
      kind: v.literal("push"),
      replicaId: v.string(),
      commitSeq: v.int64(),
      consumedSeq: v.int64(),
      mutationId: v.string(),
      replayId: v.string(),
      fingerprint: v.string(),
      logicalFingerprint: v.string(),
      runtime: storedRuntimeValidator,
      resultHash: v.string(),
      mutationTime: v.number(),
      randomSeed: v.string(),
      reads: v.array(readWitnessValidator),
      inserts: v.array(insertRefValidator),
      schedules: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
      uploads: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
      crdt: v.array(crdtEffectValidator),
      revisionCheckpoints: v.array(revisionCheckpointValidator),
    }),
    v.null(),
  ),
  handler: async (ctx, args) => {
    const tokenHash = await replayTokenHash(args.requestId, args.functionName);
    const replay = await ctx.db
      .query("replays")
      .withIndex("by_tokenhash", (q) => q.eq("tokenHash", tokenHash))
      .unique();
    if (!replay || replay.consumedAt !== undefined || replay.expiresAt < readTime()) return null;
    const crdt = await replayEffectsRead(ctx, replay);
    const revisionCheckpoints = await revisionCheckpointsRead(ctx, replay.revisionCheckpoints);
    const runtime = replay.runtime;
    const consumedAt = readTime();
    await ctx.db.patch("replays", replay._id, { consumedAt });
    return {
      kind: replay.kind,
      replicaId: replay.replicaId,
      commitSeq: replay.commitSeq,
      consumedSeq: replay.consumedSeq,
      mutationId: replay.mutationId,
      replayId: replay.replayId,
      fingerprint: replay.fingerprint,
      logicalFingerprint: replay.logicalFingerprint,
      runtime,
      resultHash: replay.resultHash,
      mutationTime: replay.mutationTime,
      randomSeed: replay.randomSeed,
      reads: replay.reads,
      inserts: replay.inserts,
      schedules: replay.schedules,
      uploads: replay.uploads,
      crdt,
      revisionCheckpoints,
    };
  },
});

export const pull = query({
  args: {
    runtime: runtimeValidator,
    rows: v.array(rowInputValidator),
  },
  returns: v.object({
    members: v.array(v.object({ table: v.string(), rowId: v.string() })),
    changes: v.array(pullChangeValidator),
    crdt: v.array(pullCrdtValidator),
  }),
  handler: async (ctx, args) => {
    if (args.rows.length > MAX_ROWS) {
      throw new Error("Embedded pull exceeds its bounded row window.");
    }
    assertRuntime(args.runtime);
    const current = new Map(
      args.rows.map((row) => [memberKey(row.table, row.rowId), row] as const),
    );
    const members = [...current.values()]
      .map(({ table, rowId }) => ({ table, rowId }))
      .sort((left, right) => {
        const leftKey = memberKey(left.table, left.rowId);
        const rightKey = memberKey(right.table, right.rowId);
        return leftKey < rightKey ? -1 : leftKey > rightKey ? 1 : 0;
      });
    const changes = await Promise.all(
      [...current.values()].map(async (row) => ({
        op: "put" as const,
        plainHash: await hashDocument(row.fields, row.crdtFields),
        table: row.table,
        rowId: row.rowId,
        fields: row.fields,
      })),
    );
    return {
      members,
      changes,
      crdt: await crdtRead(ctx, args.rows),
    };
  },
});

export const causalRead = query({
  args: {
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    epoch: v.number(),
    cursor: v.union(v.string(), v.null()),
  },
  returns: v.union(
    v.object({ kind: v.literal("stale") }),
    v.object({
      effects: v.array(
        v.object({ effectId: v.string(), cursor: v.string(), bytes: v.bytes(), hash: v.string() }),
      ),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
    }),
  ),
  handler: async (ctx, args) => {
    const field = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("field", args.field),
      )
      .unique();
    if (!field || field.detached || field.epoch !== args.epoch) return { kind: "stale" as const };
    const page = await effectPageRead(
      ctx,
      field,
      args.cursor === null ? undefined : cursorParse(args.cursor),
      MAX_PULL_CRDT_PAYLOADS,
    );
    return {
      effects: page.effects.map(appliedEffectWire),
      continueCursor: page.continueCursor === undefined ? null : cursorWire(page.continueCursor),
      isDone: page.continueCursor === undefined,
    };
  },
});

export const checkpointRead = query({
  args: {
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    checkpointId: v.id("checkpoints"),
    epoch: v.number(),
    cursor: v.union(v.string(), v.null()),
  },
  returns: v.union(
    v.object({ kind: v.literal("stale") }),
    v.object({
      checkpoint: crdtCheckpointManifestValidator,
      chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.string() })),
      effects: v.array(
        v.object({ effectId: v.string(), cursor: v.string(), bytes: v.bytes(), hash: v.string() }),
      ),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
    }),
  ),
  handler: async (ctx, args) => {
    const checkpoint = await ctx.db.get("checkpoints", args.checkpointId);
    if (
      !checkpoint ||
      checkpoint.state !== "ready" ||
      !checkpoint.blobId ||
      checkpoint.epoch !== args.epoch
    )
      return { kind: "stale" as const };
    const field = await ctx.db.get("fields", checkpoint.fieldId);
    if (
      !field ||
      field.detached ||
      field.table !== args.table ||
      field.rowId !== args.rowId ||
      field.field !== args.field ||
      field.epoch !== args.epoch
    )
      return { kind: "stale" as const };
    const manifest = checkpointWire(checkpoint);
    if (manifest === undefined) return { kind: "stale" as const };
    const phase = checkpointPullPhase(args.cursor);
    if (phase.kind === "chunks") {
      const blobId = checkpoint.blobId;
      const page = await ctx.db
        .query("chunks")
        .withIndex("by_blobid_and_ordinal", (q) =>
          phase.ordinal === 0
            ? q.eq("blobId", blobId)
            : q.eq("blobId", blobId).gt("ordinal", phase.ordinal - 1),
        )
        .take(MAX_PULL_CHECKPOINT_CHUNKS + 1);
      const chunks = page.slice(0, MAX_PULL_CHECKPOINT_CHUNKS);
      if (chunks.some((chunk, index) => chunk.ordinal !== phase.ordinal + index))
        return { kind: "stale" as const };
      const nextOrdinal = phase.ordinal + chunks.length;
      return {
        checkpoint: manifest,
        chunks: chunks.map(({ ordinal, bytes, hash }) => ({ ordinal, bytes, hash })),
        effects: [],
        continueCursor:
          page.length > chunks.length
            ? `chunks:${nextOrdinal}`
            : `effects:${manifest.throughCursor ?? ""}`,
        isDone: false,
      };
    }
    const floor = phase.cursor === undefined ? checkpoint.throughCursor : cursorParse(phase.cursor);
    const page = await effectPageRead(ctx, field, floor, MAX_PULL_CRDT_PAYLOADS);
    return {
      checkpoint: manifest,
      chunks: [],
      effects: page.effects.map(appliedEffectWire),
      continueCursor: page.continueCursor === undefined ? null : cursorWire(page.continueCursor),
      isDone: page.continueCursor === undefined,
    };
  },
});

function checkpointPullPhase(
  cursor: string | null,
): { kind: "chunks"; ordinal: number } | { kind: "effects"; cursor: string | undefined } {
  if (cursor === null) return { kind: "chunks", ordinal: 0 };
  if (cursor.startsWith("chunks:")) {
    const ordinal = Number(cursor.slice("chunks:".length));
    if (!Number.isSafeInteger(ordinal) || ordinal < 0)
      throw new Error("CRDT checkpoint chunk cursor is invalid.");
    return { kind: "chunks", ordinal };
  }
  if (cursor.startsWith("effects:")) {
    const value = cursor.slice("effects:".length);
    return { kind: "effects", cursor: value === "" ? undefined : value };
  }
  return { kind: "effects", cursor };
}

export const materialize = query({
  args: {
    rows: v.array(v.object({ table: v.string(), rowId: v.string(), fields: v.array(v.string()) })),
  },
  returns: v.array(v.object({ table: v.string(), rowId: v.string(), values: v.any() })),
  handler: async (ctx, args) => {
    const requests = new Map<string, { table: string; rowId: string; fields: Set<string> }>();
    for (const row of args.rows) {
      const key = memberKey(row.table, row.rowId);
      const request = requests.get(key) ?? {
        table: row.table,
        rowId: row.rowId,
        fields: new Set<string>(),
      };
      for (const field of row.fields) request.fields.add(field);
      requests.set(key, request);
    }
    if (requests.size > MAX_MATERIALIZE_ROWS)
      throw new Error("CRDT materialization exceeds its row bound.");
    let requestedFields = 0;
    for (const request of requests.values()) requestedFields += request.fields.size;
    if (requestedFields > MAX_MATERIALIZE_FIELDS)
      throw new Error("CRDT materialization exceeds its field bound; fields count per row.");
    const orderedRequests = [...requests.values()];
    const fieldRows = await Promise.allSettled(
      orderedRequests.map((request) =>
        ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", request.table).eq("rowId", request.rowId),
          )
          .take(MAX_CRDT_FIELDS_PER_ROW + 1),
      ),
    );
    const resolvedFieldRows = fieldRows.map((fieldRow) => {
      if (fieldRow.status === "rejected") throw fieldRow.reason;
      if (fieldRow.value.length > MAX_CRDT_FIELDS_PER_ROW)
        throw new Error("CRDT materialization row has too many fields.");
      return fieldRow.value;
    });
    // Every field is read at once and the row budget is settled afterwards: a list result
    // re-executes on any listed row's change, and reading its fields one after another would
    // charge a database round trip per field to every re-execution. Each read is still bounded
    // by the one-field caps, so the budget's refusals hold; only the order they are found in
    // differs.
    const engines = engineCache();
    const materializedRows = await Promise.all(
      orderedRequests.map(async (request, index) => {
        const fields = resolvedFieldRows[index]!.filter(
          (field) => !field.detached && request.fields.has(field.field),
        );
        const materialized = await Promise.all(
          fields.map((field) => fieldMaterialize(ctx, field, engines())),
        );
        return { request, fields, materialized };
      }),
    );
    let remainingEffects = MAX_MATERIALIZE_EFFECTS;
    let remainingBytes = MAX_MATERIALIZE_BYTES;
    let remainingReadBytes = MAX_MATERIALIZE_BYTES;
    const result: Array<{ table: string; rowId: string; values: Record<string, unknown> }> = [];
    for (const { request, fields, materialized } of materializedRows) {
      const values: Record<string, unknown> = {};
      for (const [index, field] of fields.entries()) {
        const entry = materialized[index]!;
        remainingEffects -= entry.effects;
        remainingBytes -= entry.bytes;
        remainingReadBytes -= entry.readBytes;
        if (remainingEffects < 0)
          throw new Error(
            "CRDT materialization exhausted its row effect budget across the requested fields; materialize fewer fields per read.",
          );
        if (remainingBytes < 0 || remainingReadBytes < 0)
          throw new Error(
            "CRDT materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.",
          );
        values[field.field] = entry.value;
      }
      result.push({ table: request.table, rowId: request.rowId, values });
    }
    return result;
  },
});

export const progress = mutation({
  args: {
    replicaId: v.string(),
    consumedSeq: v.int64(),
    identity: v.optional(v.string()),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    await replicaProgress(ctx, args.identity, args.replicaId, undefined, args.consumedSeq);
    return null;
  },
});

async function replicaProgress(
  ctx: MutationCtx,
  identity: string | undefined,
  replicaId: string,
  seenSeq: bigint | undefined,
  consumedSeq: bigint,
): Promise<DataModel["replicas"]["document"] | null> {
  assertReplicaId(replicaId);
  if (consumedSeq < 0n || (seenSeq !== undefined && seenSeq < 0n)) {
    throw new Error("Replica progress sequences must be non-negative.");
  }
  if (seenSeq !== undefined && consumedSeq >= seenSeq) {
    throw new Error("Replica consumed sequence cannot include the current mutation.");
  }
  const replica = await ctx.db
    .query("replicas")
    .withIndex("by_identity_and_replicaid", (q) =>
      q.eq("identity", identity).eq("replicaId", replicaId),
    )
    .unique();
  if (replica === null && seenSeq === undefined) return null;
  const nextSeen = seenSeq === undefined ? replica!.seenSeq : maxInt64(replica?.seenSeq, seenSeq);
  const acknowledged =
    seenSeq === undefined && replica !== null
      ? minInt64(consumedSeq, replica.seenSeq)
      : consumedSeq;
  const nextConsumed = maxInt64(replica?.consumedSeq, acknowledged);
  if (nextSeen - nextConsumed > BigInt(MAX_SETTLEMENT_PRUNE)) {
    throw new Error("Replica progress exceeds the supported in-flight window.");
  }
  if (replica === null) {
    const id = await ctx.db.insert("replicas", {
      ...(identity === undefined ? {} : { identity }),
      replicaId,
      seenSeq: nextSeen,
      consumedSeq: nextConsumed,
    });
    const inserted = await ctx.db.get("replicas", id);
    if (inserted === null) throw new Error("Replica progress was not stored.");
    if (consumedSeq > 0n) await settlementsPrune(ctx, inserted);
    return inserted;
  }
  if (replica.seenSeq === nextSeen && replica.consumedSeq === nextConsumed) return replica;
  await ctx.db.patch("replicas", replica._id, { seenSeq: nextSeen, consumedSeq: nextConsumed });
  const updated = { ...replica, seenSeq: nextSeen, consumedSeq: nextConsumed };
  if (nextConsumed > replica.consumedSeq) await settlementsPrune(ctx, updated);
  return updated;
}

function maxInt64(left: bigint | undefined, right: bigint): bigint {
  return left === undefined || right > left ? right : left;
}

function minInt64(left: bigint, right: bigint): bigint {
  return left < right ? left : right;
}

async function mutationLogicalRead(
  ctx: MutationCtx,
  identity: string | undefined,
  mutationId: string,
) {
  return await ctx.db
    .query("mutations")
    .withIndex("by_identity_and_mutationid", (q) =>
      q.eq("identity", identity).eq("mutationId", mutationId),
    )
    .order("desc")
    .first();
}

async function mutationReplayRead(
  ctx: MutationCtx,
  identity: string | undefined,
  replayId: string,
) {
  return await ctx.db
    .query("mutations")
    .withIndex("by_identity_and_replayid", (q) =>
      q.eq("identity", identity).eq("replayId", replayId),
    )
    .unique();
}

function mutationIdReuse(priorOutcome: "applied" | "conflict" | "rejected" | "rebase"): never {
  throw new ConvexError({
    code: "EMBEDDED_MUTATION_ID_REUSE",
    message: "Mutation ID was reused for a different logical mutation or replay attempt.",
    priorOutcome,
  });
}

async function crdtRead(
  ctx: QueryCtx,
  rows: Array<{ table: string; rowId: string; crdtFields: string[] }>,
) {
  const result: Array<{
    table: string;
    rowId: string;
    field: string;
    kind: "text" | "count" | "doc" | "set";
    epoch: number;
    checkpoint?: { id: string; epoch: number; bytes: number; hash: string; throughCursor?: string };
    latestCursor?: string;
    recent?: {
      after: string | null;
      effects: Array<{ effectId: string; cursor: string; bytes: ArrayBuffer; hash: string }>;
    };
  }> = [];
  for (const row of rows) {
    if (row.crdtFields.length > MAX_CRDT_FIELDS_PER_ROW) {
      throw new Error(
        `Embedded pull accepts at most ${MAX_CRDT_FIELDS_PER_ROW} CRDT fields per row.`,
      );
    }
  }
  const fields = await Promise.all(
    rows.flatMap((row) =>
      row.crdtFields.map(async (fieldName) => {
        const field = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", row.table).eq("rowId", row.rowId).eq("field", fieldName),
          )
          .unique();
        if (!field || field.detached) return undefined;
        const [checkpoint, tail] = await Promise.all([
          readyCheckpointRead(ctx, field),
          recentTailRead(ctx, field),
        ]);
        return { field, checkpoint, ...tail };
      }),
    ),
  );
  for (const entry of fields) {
    if (entry === undefined) continue;
    const { field, checkpoint, latestCursor, recent } = entry;
    const manifest = checkpoint === undefined ? undefined : checkpointWire(checkpoint);
    result.push({
      table: field.table,
      rowId: field.rowId,
      field: field.field,
      kind: field.kind,
      epoch: field.epoch,
      ...(manifest === undefined ? {} : { checkpoint: manifest }),
      ...(latestCursor === undefined ? {} : { latestCursor }),
      ...(recent === undefined ? {} : { recent }),
    });
  }
  return result;
}

/** A ready checkpoint as the wire carries it; `undefined` while its blob is still staging. */
function checkpointWire(checkpoint: DataModel["checkpoints"]["document"]) {
  if (checkpoint.bytes === undefined || checkpoint.hash === undefined) return undefined;
  return {
    id: checkpoint._id,
    epoch: checkpoint.epoch,
    bytes: checkpoint.bytes,
    hash: checkpoint.hash,
    ...(checkpoint.throughCursor === undefined
      ? {}
      : { throughCursor: cursorWire(checkpoint.throughCursor) }),
  };
}

/** The cursor of an applied effect; the log holds nothing else past a page's start. */
function appliedCursor(effect: CrdtPayload): bigint {
  // A read never sees the placeholder: it resolves when the appending mutation commits, and a
  // read runs in another transaction.
  if (effect.state !== "applied" || typeof effect.appendCursor !== "bigint") {
    throw new Error("CRDT causal log contains an uncommitted effect.");
  }
  return effect.appendCursor;
}

function appliedEffectWire(effect: CrdtPayload) {
  return {
    effectId: effect.effectId,
    cursor: cursorWire(appliedCursor(effect)),
    bytes: effect.bytes,
    hash: effect.hash,
  };
}

/**
 * One page of a field's log past `after`, oldest first. The effects one mutation applied share a
 * cursor, and a cursor is the only place a page can end: a page that would end inside such a run
 * carries the rest of the run too, so the cursor it continues from names a boundary every replica
 * agrees on.
 */
async function effectPageRead(
  ctx: QueryCtx,
  field: CrdtField,
  after: bigint | undefined,
  limit: number,
): Promise<{ effects: CrdtPayload[]; continueCursor: bigint | undefined }> {
  const page = await ctx.db
    .query("effects")
    .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
      const range = q.eq("fieldId", field._id).eq("epoch", field.epoch);
      return after === undefined ? range : range.gt("appendCursor", after);
    })
    .order("asc")
    .take(limit + 1);
  if (page.length <= limit) return { effects: page, continueCursor: undefined };
  const effects = page.slice(0, limit);
  const last = effects.at(-1)!;
  const cursor = appliedCursor(last);
  if (appliedCursor(page[limit]!) === cursor) {
    const rest = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q
          .eq("fieldId", field._id)
          .eq("epoch", field.epoch)
          .eq("appendCursor", cursor)
          .gt("ordinal", last.ordinal ?? 0),
      )
      .order("asc")
      .collect();
    effects.push(...rest);
  }
  return { effects, continueCursor: cursor };
}

/** The newest applied effects carried on the pull result; bounded so a result stays small. */
const RECENT_TAIL_EFFECTS = 16;
const RECENT_TAIL_BYTES = 16 * 1024;
/**
 * A window is carried only while the field is being edited. A replica behind on a field that has
 * been quiet this long caught up through an ordinary fetch long ago, so the window would only add
 * bytes to every subscriber's result — a list of documents carries every listed field.
 */
const RECENT_TAIL_ACTIVE_MS = 30_000;

type RecentTail = {
  after: string | null;
  effects: Array<{ effectId: string; cursor: string; bytes: ArrayBuffer; hash: string }>;
};

/**
 * The field's latest cursor and, while the field is active, its newest effects — newest-first
 * from the index, oldest-first on the wire. One more than the window is read so `after` names the
 * cursor the window follows; a window that reaches the first effect follows nothing.
 *
 * The latest effect is read on its own before the window: a list result carries every listed
 * field, and the effect payloads of a quiet field's window would otherwise be read on every
 * re-execution the list's rows provoke, only to be dropped here.
 */
async function recentTailRead(
  ctx: QueryCtx | MutationCtx,
  field: CrdtField,
): Promise<{ latestCursor?: string; recent?: RecentTail }> {
  const tail = () =>
    ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .order("desc");
  const latest = await tail().first();
  if (latest === null) return {};
  const latestCursor = cursorWire(appliedCursor(latest));
  if (readTime() - latest._creationTime > RECENT_TAIL_ACTIVE_MS) return { latestCursor };
  const newest = await tail().take(RECENT_TAIL_EFFECTS + 1);
  let window: CrdtPayload[] = [];
  let bytes = 0;
  let after: string | null = null;
  for (const [index, effect] of newest.entries()) {
    const oversized = bytes + effect.bytes.byteLength > RECENT_TAIL_BYTES;
    if (index === RECENT_TAIL_EFFECTS || (oversized && window.length > 0)) {
      // The effects one mutation applied share a cursor and travel together: a window that
      // would cut into that run starts after the whole run instead.
      const boundary = appliedCursor(effect);
      window = window.filter((held) => appliedCursor(held) !== boundary);
      after = cursorWire(boundary);
      break;
    }
    bytes += effect.bytes.byteLength;
    window.push(effect);
  }
  window.reverse();
  return { latestCursor, recent: { after, effects: window.map(appliedEffectWire) } };
}

function effectTailRead(
  ctx: QueryCtx | MutationCtx,
  field: CrdtField,
  throughCursor: bigint | undefined,
  limit: number,
) {
  return ctx.db
    .query("effects")
    .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
      throughCursor === undefined
        ? q.eq("fieldId", field._id).eq("epoch", field.epoch)
        : q.eq("fieldId", field._id).eq("epoch", field.epoch).gt("appendCursor", throughCursor),
    )
    .take(limit);
}

async function materializeEffectTailRead(
  ctx: QueryCtx,
  field: CrdtField,
  throughCursor: bigint | undefined,
  effectBudget: number,
  byteBudget: number,
  readBudget: number,
  byteError: string,
): Promise<{ effects: CrdtPayload[]; readBytes: number }> {
  const page = await paginator(ctx.db, schema)
    .query("effects")
    .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
      throughCursor === undefined
        ? q.eq("fieldId", field._id).eq("epoch", field.epoch)
        : q.eq("fieldId", field._id).eq("epoch", field.epoch).gt("appendCursor", throughCursor),
    )
    .paginate({
      numItems: effectBudget + 1,
      maximumBytesRead: readBudget,
      cursor: null,
    });
  const readBytes = page.page.reduce(
    (total, effect) => total + getDocumentSize(effect as Record<string, Value>),
    0,
  );
  if (page.pageStatus === "SplitRequired") throw new Error(byteError);
  let importedBytes = 0;
  for (const effect of page.page) {
    if (effect.state === "applied" && effect.appendCursor !== undefined) {
      importedBytes += effect.bytes.byteLength;
      if (importedBytes > byteBudget) throw new Error(byteError);
    }
  }
  return { effects: page.page, readBytes };
}

async function latestCursorRead(
  ctx: QueryCtx | MutationCtx,
  field: CrdtField,
): Promise<bigint | undefined> {
  const latest = await ctx.db
    .query("effects")
    .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
      q.eq("fieldId", field._id).eq("epoch", field.epoch),
    )
    .order("desc")
    .first();
  return latest === null ? undefined : appliedCursor(latest);
}

export const witnessRead = query({
  args: {
    rows: v.array(v.object({ table: v.string(), rowId: v.string() })),
  },
  returns: v.array(
    v.object({
      table: v.string(),
      rowId: v.string(),
      crdt: v.array(
        v.object({
          field: v.string(),
          epoch: v.number(),
          cursor: v.optional(v.string()),
        }),
      ),
    }),
  ),
  handler: async (ctx, args) => {
    if (args.rows.length > MAX_ROWS) {
      throw new Error(`Embedded witness read accepts at most ${MAX_ROWS} rows.`);
    }
    return await Promise.all(
      args.rows.map(async (address) => {
        const crdt = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", address.table).eq("rowId", address.rowId),
          )
          .take(MAX_CRDT_FIELDS_PER_ROW + 1);
        if (crdt.length > MAX_CRDT_FIELDS_PER_ROW) {
          throw new Error(
            `Embedded witness read accepts at most ${MAX_CRDT_FIELDS_PER_ROW} CRDT fields per row.`,
          );
        }
        return {
          table: address.table,
          rowId: address.rowId,
          crdt: await Promise.all(
            crdt
              .filter((field) => !field.detached)
              .map(async (field) => {
                const latest = await latestCursorRead(ctx, field);
                return {
                  field: field.field,
                  epoch: field.epoch,
                  ...(latest === undefined ? {} : { cursor: cursorWire(latest) }),
                };
              }),
          ),
        };
      }),
    );
  },
});

async function crdtDetach(
  ctx: MutationCtx,
  changes: Array<{ op: "put" | "del"; table: string; rowId: string }>,
): Promise<void> {
  for (const change of changes) {
    if (change.op !== "del") continue;
    const crdtFields = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", change.table).eq("rowId", change.rowId),
      )
      .take(MAX_CRDT_FIELDS_PER_ROW + 1);
    if (crdtFields.length > MAX_CRDT_FIELDS_PER_ROW) {
      throw new Error(
        `Embedded delete accepts at most ${MAX_CRDT_FIELDS_PER_ROW} CRDT fields per row.`,
      );
    }
    for (const field of crdtFields) {
      if (!field.detached) {
        await ctx.db.patch("fields", field._id, {
          detached: true,
          updatedAt: readTime(),
        });
      }
    }
  }
}

async function crdtWrite(
  ctx: MutationCtx,
  effect: Infer<typeof crdtEffectValidator>,
  ordinal: number,
  engine: () => FieldEngine,
  replayId?: string,
  settlement?: {
    mutationId: string;
    inserts: readonly { ordinal: number; table: string; id: string }[];
  },
  targets: readonly { table: string; rowId: string }[] = [],
): Promise<{ fieldId: CrdtField["_id"]; epoch: number; fold: boolean }> {
  if (
    effect.effectId.length === 0 ||
    effect.payload.byteLength === 0 ||
    effect.payload.byteLength > MAX_CRDT_PAYLOAD_BYTES
  ) {
    throw new Error(`CRDT payload must contain 1-${MAX_CRDT_PAYLOAD_BYTES} bytes.`);
  }
  if (effect.hash !== (await bytesHash(effect.payload))) {
    throw new Error("CRDT effect hash does not match its causal bytes.");
  }
  if (
    !/^[0-9a-f]{32}$/.test(effect.actorId) ||
    effect.actorId === "00000000000000000000000000000000"
  ) {
    throw new Error("CRDT actor ID must be a nonzero lowercase 32-hex string.");
  }
  const intent = (
    typeof effect.intent === "object" && effect.intent !== null ? effect.intent : {}
  ) as { op?: unknown; updateHash?: unknown };
  const initialize = intent.op === "initialize";
  if (initialize && effect.actorId !== SEED_ACTOR) {
    throw new Error("CRDT initialization must use the reserved seed actor.");
  }
  const [found, staged] = await Promise.all([
    ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", effect.table).eq("rowId", effect.rowId).eq("field", effect.field),
      )
      .unique(),
    replayId === undefined ? null : stagedEffectRead(ctx, replayId, effect),
  ]);
  let field = found;
  if (field && (field.kind !== effect.kind || field.detached)) {
    throw new Error("CRDT field kind or epoch does not match the active field.");
  }
  if (!field) {
    const lineage = await lineageRead(ctx, effect);
    const fieldId = await ctx.db.insert("fields", {
      key: JSON.stringify([effect.table, effect.rowId, effect.field]),
      table: effect.table,
      rowId: effect.rowId,
      field: effect.field,
      kind: effect.kind,
      epoch: lineage?.epoch ?? 0,
      detached: false,
      createdAt: readTime(),
      updatedAt: readTime(),
    });
    field = await ctx.db.get("fields", fieldId);
    if (!field) throw new Error("Created CRDT field was not readable.");
  }
  // The lineage, the prior effect, and the placement are independent reads of one field. A
  // replayed effect is settled from `prior` alone: its placement against a clock that already
  // holds it is not consulted, so that outcome is held, not thrown.
  const [, prior, placement] = await Promise.all([
    lineageEnsure(ctx, effect, field.epoch, settlement),
    ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_effectid", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("effectId", effect.effectId),
      )
      .unique(),
    effectPlace(ctx, field, effect, intent, engine, targets).then(
      (frames) => ({ frames }),
      (error: unknown) => ({ error }),
    ),
  ]);
  if (prior) {
    if (
      prior.state !== "applied" ||
      prior.appendCursor === undefined ||
      prior.rowId !== effect.rowId ||
      !effectMatches(prior, effect)
    ) {
      throw new Error("CRDT effect ID was reused with different causal bytes.");
    }
    return { fieldId: field._id, epoch: field.epoch, fold: false };
  }
  if (!("frames" in placement)) throw placement.error;
  if (staged) {
    if (staged.state !== "staged" || !effectMatches(staged, effect))
      throw new Error("CRDT staged effect changed before commit.");
    await ctx.db.patch("effects", staged._id, {
      state: "applied",
      fieldId: field._id,
      epoch: field.epoch,
      rowId: effect.rowId,
      appendCursor: ctx.db.vars.commitTs,
      ordinal,
    });
  } else {
    await ctx.db.insert("effects", {
      ...effectColumns(effect),
      state: "applied",
      fieldId: field._id,
      epoch: field.epoch,
      appendCursor: ctx.db.vars.commitTs,
      ordinal,
    });
  }
  for (const frame of placement.frames) {
    await ctx.db.insert("groups", {
      fieldId: field._id,
      epoch: field.epoch,
      groupId: frame.groupId,
      effectId: effect.effectId,
      height: frame.height,
    });
  }
  return {
    fieldId: field._id,
    epoch: field.epoch,
    fold: placement.frames.some((frame) => frame.height % FOLD_EVERY_HEIGHT === 0n),
  };
}

/**
 * Place an effect's groups on the field's clock.
 *
 * A structural update — one the application authorized by digest — is proven by its context
 * alone: the frames decode canonically, name the declared actor and epoch, and stand on groups
 * this field applied, read one row each. The engine is not consulted and no history is read;
 * whether the operations themselves apply is the merge's deterministic refusal on every replica,
 * the deployment's fold included. An intent-derived group is re-derived against the field's
 * state, which is the one path that still imports the causal base.
 */
async function effectPlace(
  ctx: MutationCtx,
  field: CrdtField,
  effect: Infer<typeof crdtEffectValidator>,
  intent: { op?: unknown; updateHash?: unknown },
  engine: () => FieldEngine,
  targets: readonly { table: string; rowId: string }[],
): Promise<Array<{ groupId: string; height: bigint }>> {
  if (intent.op === "apply") {
    if (intent.updateHash !== effect.hash) {
      throw new Error("CRDT causal bytes do not match the application-authorized intent.");
    }
    if (effect.actorId === SEED_ACTOR) {
      throw new Error("CRDT structural update cannot be authored by the seed actor.");
    }
    let frames;
    try {
      frames = decodeUpdate(new Uint8Array(effect.payload));
    } catch {
      throw new Error("CRDT causal bytes do not match the application-authorized intent.");
    }
    if (
      frames.length === 0 ||
      frames.some((frame) => frame.decoded.group.actorId !== effect.actorId)
    ) {
      throw new Error("CRDT causal bytes do not match the application-authorized intent.");
    }
    const placement = await placeUpdate(ctx, field, frames);
    if (placement.kind === "deferred") throw deferredContext(targets);
    if (placement.kind === "refused") {
      throw new Error(`CRDT causal bytes do not stand on this field: ${placement.reason}.`);
    }
    return placement.frames.map(({ groupId, height }) => ({ groupId, height }));
  }
  const verifier = engine();
  await effectVerify(ctx, field, effect, verifier, targets);
  const placed = verifier.placed();
  if (placed === undefined) {
    throw new Error("CRDT intent-derived group was admitted without a placement.");
  }
  return [placed];
}

function deferredContext(targets: readonly { table: string; rowId: string }[]): ConvexError<Value> {
  // The group stands on an earlier push of its own author that this deployment has not applied.
  // That push is retained at the replica's queue front, so this one is retried behind it.
  return new ConvexError({
    code: "EMBEDDED_REBASE",
    message: "A CRDT group stands on causal history the deployment has not applied yet.",
    targets: targets.map(({ table, rowId }) => ({ table, rowId })),
  });
}

async function stagedEffectWrite(
  ctx: MutationCtx,
  replayId: string,
  effect: Parameters<typeof crdtWrite>[1],
): Promise<void> {
  if (effect.hash !== (await bytesHash(effect.payload)))
    throw new Error("CRDT staged effect hash does not match its causal bytes.");
  const prior = await stagedEffectRead(ctx, replayId, effect);
  if (prior) {
    if (prior.state !== "staged" || prior.rowId !== effect.rowId || !effectMatches(prior, effect))
      throw new Error("CRDT staged effect ID was reused.");
    return;
  }
  await ctx.db.insert("effects", { ...effectColumns(effect), replayId, state: "staged" });
}

async function replayEffectsRead(ctx: MutationCtx, replay: DataModel["replays"]["document"]) {
  return await Promise.all(
    replay.crdt.map(async (ref) => {
      const effect = await ctx.db
        .query("effects")
        .withIndex("by_replayid_and_effectid", (q) =>
          q.eq("replayId", replay.replayId).eq("effectId", ref.effectId),
        )
        .unique();
      if (
        !effect ||
        effect.state !== "staged" ||
        effect.hash !== ref.hash ||
        effect.actorId !== ref.actorId ||
        effect.table !== ref.table ||
        effect.rowId !== ref.rowId ||
        effect.field !== ref.field ||
        effect.kind !== ref.kind ||
        JSON.stringify(effect.intent) !== JSON.stringify(ref.intent)
      )
        throw new Error("CRDT replay effect is missing or changed.");
      return { ...ref, payload: effect.bytes };
    }),
  );
}

function bytesEqual(left: ArrayBuffer, right: ArrayBuffer): boolean {
  const a = new Uint8Array(left);
  const b = new Uint8Array(right);
  return a.byteLength === b.byteLength && a.every((value, index) => value === b[index]);
}

function effectColumns(effect: Parameters<typeof crdtWrite>[1]) {
  return {
    effectId: effect.effectId,
    table: effect.table,
    rowId: effect.rowId,
    field: effect.field,
    kind: effect.kind,
    actorId: effect.actorId,
    intent: effect.intent,
    bytes: effect.payload,
    hash: effect.hash,
    createdAt: readTime(),
  };
}

async function stagedEffectRead(
  ctx: MutationCtx,
  replayId: string,
  effect: Parameters<typeof crdtWrite>[1],
) {
  return await ctx.db
    .query("effects")
    .withIndex("by_replayid_and_effectid", (q) =>
      q.eq("replayId", replayId).eq("effectId", effect.effectId),
    )
    .unique();
}

function effectMatches(row: CrdtPayload, effect: Parameters<typeof crdtWrite>[1]): boolean {
  return (
    row.hash === effect.hash &&
    row.actorId === effect.actorId &&
    row.table === effect.table &&
    row.field === effect.field &&
    row.kind === effect.kind &&
    JSON.stringify(row.intent) === JSON.stringify(effect.intent) &&
    bytesEqual(row.bytes, effect.payload)
  );
}

const MAX_VERIFY_EFFECTS = MAX_MATERIALIZE_EFFECTS;
const MAX_VERIFY_BYTES = MAX_MATERIALIZE_BYTES;
const MAX_VERIFY_CHECKPOINT_CHUNKS = WIRE_CHECKPOINT_MAX_BYTES / WIRE_BLOB_CHUNK_BYTES;

async function effectVerify(
  ctx: MutationCtx,
  field: CrdtField,
  effect: {
    actorId: string;
    kind: "text" | "count" | "doc" | "set";
    payload: ArrayBuffer;
    intent: unknown;
  },
  engine: FieldEngine,
  targets: readonly { table: string; rowId: string }[],
): Promise<VerifiedBase> {
  const sources: ArrayBuffer[] = [];
  const initialize =
    typeof effect.intent === "object" &&
    effect.intent !== null &&
    (effect.intent as { op?: unknown }).op === "initialize";
  const checkpoint = await readyCheckpointRead(ctx, field);
  const [chunks, effects] = await Promise.all([
    checkpoint?.blobId
      ? ctx.db
          .query("chunks")
          .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", checkpoint.blobId!))
          .take(MAX_VERIFY_CHECKPOINT_CHUNKS + 1)
      : [],
    effectTailRead(ctx, field, checkpoint?.throughCursor, MAX_VERIFY_EFFECTS + 1),
  ]);
  if (chunks.length > MAX_VERIFY_CHECKPOINT_CHUNKS)
    throw new Error("CRDT verification checkpoint exceeds its bounded source.");
  if (chunks.length > 0) sources.push(checkpointJoin(chunks));
  const checkpointBytes = sources.reduce((total, source) => total + source.byteLength, 0);
  const checkpointClock =
    checkpoint?.clock === undefined ? undefined : clockDecode(checkpoint.clock);
  if (effects.length > MAX_VERIFY_EFFECTS) {
    throw new Error("CRDT verification history exceeds its bounded source.");
  }
  if (initialize && (checkpoint !== undefined || effects.length !== 0)) {
    throw new Error("CRDT initialization requires an empty causal base.");
  }
  sources.push(...effects.map((entry) => entry.bytes));
  const bytes = sources.reduce(
    (total, source) => total + source.byteLength,
    effect.payload.byteLength,
  );
  if (bytes > MAX_VERIFY_BYTES) {
    throw new Error("CRDT verification bytes exceed the bounded source.");
  }
  engine.reset();
  sources.forEach((source, index) =>
    index === 0 && checkpointBytes > 0
      ? engine.importCheckpoint(source, checkpointClock)
      : engine.import(source),
  );
  const intent = new TextEncoder().encode(
    JSON.stringify({
      kind: effect.kind,
      actorId: effect.actorId,
      intent: effect.intent,
    }),
  );
  switch (await engine.verify(intent.buffer, effect.payload)) {
    case "admitted":
      break;
    case "refused":
      throw new Error("CRDT causal bytes do not match the application-authorized intent.");
    case "deferred":
      // The group stands on an earlier push of its own author that this deployment held back.
      // That push is retained at the replica's queue front, so this one is retried behind it.
      throw new ConvexError({
        code: "EMBEDDED_REBASE",
        message: "A CRDT group stands on causal history the deployment has not applied yet.",
        targets: targets.map(({ table, rowId }) => ({ table, rowId })),
      });
  }
  return {
    checkpointBytes,
    checkpointId: checkpoint?._id,
    tail: effects.length,
    tailBytes: bytes - checkpointBytes - effect.payload.byteLength,
  };
}

interface VerifiedBase {
  checkpointBytes: number;
  checkpointId?: DataModel["checkpoints"]["document"]["_id"];
  tail: number;
  tailBytes: number;
}

const MIN_FOLD_TAIL_EFFECTS = 4;
const removeRows = (chunks: number) => chunks + 2;

function foldDue(base: { checkpointBytes: number; tail: number; tailBytes: number }): boolean {
  if (base.tail < MIN_FOLD_TAIL_EFFECTS) return false;
  return base.tailBytes * base.tail >= 2 * base.checkpointBytes;
}

const foldArgs = { fieldId: v.id("fields"), epoch: v.number() };

/**
 * Fold a field's tail into a checkpoint, off the push path.
 *
 * A push only appends; it schedules this when a group lands at a fold height. The fold reads the
 * base and the tail at one snapshot, folds them here, and writes the checkpoint through a
 * mutation that reads nothing a push writes — so neither the fold nor the pushes around it wait
 * on or conflict with each other. A fold that finds the field already folded past what it read
 * writes nothing.
 */
export const fold = internalAction({
  args: foldArgs,
  returns: v.null(),
  handler: async (ctx, args) => {
    const folded = await ctx.runQuery(internal.protocol.foldRead, args);
    if (folded === null) return null;
    const snapshot = new Uint8Array(folded.bytes);
    const chunks: ArrayBuffer[] = [];
    for (let start = 0; start < snapshot.byteLength; start += WIRE_BLOB_CHUNK_BYTES) {
      chunks.push(
        new Uint8Array(
          snapshot.subarray(start, Math.min(start + WIRE_BLOB_CHUNK_BYTES, snapshot.byteLength)),
        ).buffer,
      );
    }
    await ctx.runMutation(internal.protocol.foldWrite, {
      ...args,
      throughCursor: folded.through,
      supersedes: folded.supersedes,
      hash: await bytesHash(folded.bytes),
      chunks: await Promise.all(
        chunks.map(async (bytes) => ({ bytes, hash: await bytesHash(bytes) })),
      ),
      clock: folded.clock,
    });
    return null;
  },
});

/** The field folded at one snapshot, or `null` when there is nothing due to fold. */
export const foldRead = internalQuery({
  args: foldArgs,
  returns: v.union(
    v.null(),
    v.object({
      bytes: v.bytes(),
      clock: v.bytes(),
      through: v.int64(),
      supersedes: v.union(v.id("checkpoints"), v.null()),
    }),
  ),
  handler: async (ctx, args) => {
    const field = await ctx.db.get("fields", args.fieldId);
    if (!field || field.detached || field.epoch !== args.epoch) return null;
    const checkpoint = await readyCheckpointRead(ctx, field);
    const folded = await fieldStateFold(ctx, field, {
      chunks: MAX_VERIFY_CHECKPOINT_CHUNKS,
      effects: MAX_VERIFY_EFFECTS,
    });
    if (
      folded.bytes === null ||
      folded.through === undefined ||
      folded.through === checkpoint?.throughCursor ||
      !foldDue({
        checkpointBytes: checkpoint?.bytes ?? 0,
        tail: folded.tail,
        tailBytes: folded.tailBytes,
      })
    )
      return null;
    return {
      bytes: folded.bytes.buffer as ArrayBuffer,
      clock: clockEncode(folded.engine.exportClock()),
      through: folded.through,
      supersedes: checkpoint?._id ?? null,
    };
  },
});

export const foldWrite = internalMutation({
  args: {
    ...foldArgs,
    throughCursor: v.int64(),
    supersedes: v.union(v.id("checkpoints"), v.null()),
    hash: v.string(),
    chunks: v.array(v.object({ bytes: v.bytes(), hash: v.string() })),
    clock: v.bytes(),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    const field = await ctx.db.get("fields", args.fieldId);
    if (!field || field.detached || field.epoch !== args.epoch) return null;
    const current = await readyCheckpointRead(ctx, field);
    if ((current?._id ?? null) !== args.supersedes) return null;
    const bytes = args.chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0);
    const now = readTime();
    const prior = await ctx.db
      .query("blobs")
      .withIndex("by_hash", (q) => q.eq("hash", args.hash))
      .unique();
    let blobId = prior?._id;
    if (prior) {
      if (prior.bytes !== bytes || prior.chunks !== args.chunks.length) return null;
    } else {
      blobId = await ctx.db.insert("blobs", {
        hash: args.hash,
        bytes,
        chunks: args.chunks.length,
        state: "ready",
        createdAt: now,
        updatedAt: now,
      });
      for (const [ordinal, chunk] of args.chunks.entries()) {
        await ctx.db.insert("chunks", { blobId, ordinal, bytes: chunk.bytes, hash: chunk.hash });
      }
    }
    if (!blobId) return null;
    const checkpointId = await ctx.db.insert("checkpoints", {
      fieldId: field._id,
      epoch: field.epoch,
      throughCursor: args.throughCursor,
      state: "ready",
      blobId,
      bytes,
      hash: args.hash,
      clock: args.clock,
      createdAt: now,
      updatedAt: now,
    });
    if (current) {
      const supersededBlob = current.blobId ? await ctx.db.get("blobs", current.blobId) : null;
      if (
        !(await checkpointRemove(ctx, current, removeRows(supersededBlob?.chunks ?? 0)))?.isDone
      ) {
        await ctx.db.patch("checkpoints", checkpointId, { sourceCheckpointId: current._id });
      }
    }
    return null;
  },
});

/**
 * Retire expired replay envelopes. Off the push path: a sweep reads the whole expired range, and
 * a push that swept would conflict with every other push retiring the same rows.
 */
export const replaySweep = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await replayDelete(ctx);
    return null;
  },
});

function checkpointJoin(chunks: Array<{ ordinal: number; bytes: ArrayBuffer }>): ArrayBuffer {
  if (chunks.some((chunk, index) => chunk.ordinal !== index))
    throw new Error("CRDT checkpoint blob is incomplete.");
  const total = chunks.reduce((bytes, chunk) => bytes + chunk.bytes.byteLength, 0);
  const joined = new Uint8Array(total);
  let at = 0;
  for (const chunk of chunks) {
    joined.set(new Uint8Array(chunk.bytes), at);
    at += chunk.bytes.byteLength;
  }
  return joined.buffer;
}

async function fieldMaterialize(
  ctx: QueryCtx,
  field: CrdtField,
  engine: FieldEngine,
  effectBudget = MAX_VERIFY_EFFECTS,
  byteBudget = MAX_VERIFY_BYTES,
  readBudget = MAX_VERIFY_BYTES,
): Promise<{ value: unknown; bytes: number; readBytes: number; effects: number }> {
  const sources: ArrayBuffer[] = [];
  const checkpoint = await readyCheckpointRead(ctx, field);
  if (checkpoint?.blobId) {
    const chunkBudget = Math.min(
      MAX_VERIFY_CHECKPOINT_CHUNKS,
      Math.ceil(Math.min(byteBudget, readBudget) / WIRE_BLOB_CHUNK_BYTES),
    );
    const chunks = await ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", checkpoint.blobId!))
      .take(chunkBudget + 1);
    if (chunks.length > chunkBudget)
      throw new Error(
        chunkBudget === MAX_VERIFY_CHECKPOINT_CHUNKS
          ? "CRDT materialization checkpoint exceeds its byte bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value."
          : "CRDT materialization exhausted its row byte budget before this field's checkpoint; materialize fewer fields per read.",
      );
    sources.push(checkpointJoin(chunks));
  }
  const checkpointBytes = sources.reduce((total, source) => total + source.byteLength, 0);
  const checkpointClock =
    checkpoint?.clock === undefined ? undefined : clockDecode(checkpoint.clock);
  const byteError =
    checkpointBytes > byteBudget
      ? "CRDT materialization checkpoint bytes exceed their bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value."
      : byteBudget === MAX_VERIFY_BYTES && readBudget === MAX_VERIFY_BYTES
        ? "CRDT materialization bytes exceed their bound for one field."
        : "CRDT materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.";
  if (checkpointBytes > byteBudget || checkpointBytes > readBudget) throw new Error(byteError);
  const tailRead = await materializeEffectTailRead(
    ctx,
    field,
    checkpoint?.throughCursor,
    effectBudget,
    byteBudget - checkpointBytes,
    readBudget - checkpointBytes,
    byteError,
  );
  if (tailRead.effects.length > effectBudget)
    throw new Error(
      effectBudget === MAX_VERIFY_EFFECTS
        ? "CRDT materialization exceeds its effect bound for one field."
        : "CRDT materialization exhausted its row effect budget across the requested fields; materialize fewer fields per read.",
    );
  const tail = tailRead.effects.filter(
    (effect) => effect.state === "applied" && effect.appendCursor !== undefined,
  );
  sources.push(...tail.map((effect) => effect.bytes));
  const bytes = sources.reduce((total, source) => total + source.byteLength, 0);
  if (bytes > byteBudget) {
    throw new Error(
      checkpointBytes > byteBudget
        ? "CRDT materialization checkpoint bytes exceed their bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value."
        : byteBudget === MAX_VERIFY_BYTES
          ? "CRDT materialization bytes exceed their bound for one field."
          : "CRDT materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.",
    );
  }
  engine.reset();
  sources.forEach((source, index) =>
    index === 0 && checkpointBytes > 0
      ? engine.importCheckpoint(source, checkpointClock)
      : engine.import(source),
  );
  return {
    value: engine.materialize(field.kind),
    bytes,
    readBytes: checkpointBytes + tailRead.readBytes,
    effects: tailRead.effects.length,
  };
}

/**
 * The engine one push or one read runs against.
 *
 * One instance rather than one per field: every entry point resets it before importing that field's
 * causal base, so the state it holds never outlives the field it was built for, and a push touching
 * many fields does not pay to stand a new engine up for each.
 */
function engineCache(): () => FieldEngine {
  let engine: FieldEngine | undefined;
  return () => (engine ??= new FieldEngine());
}

function assertRuntime(runtime: {
  schemaHash: string;
  moduleGraphHash: string;
  contractId: string;
}): void {
  if (!isWireContractId(runtime.contractId)) {
    throw new ConvexError({
      code: EMBEDDED_PROTOCOL_MISMATCH,
      expected: [CURRENT_WIRE_CONTRACT_ID],
      message: `Embedded wire contract ${runtime.contractId} is not supported.`,
      received: runtime.contractId,
    });
  }
}

function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

export async function replayTokenHash(requestId: string, functionName: string): Promise<string> {
  return await hashValue({ requestId, functionName });
}
