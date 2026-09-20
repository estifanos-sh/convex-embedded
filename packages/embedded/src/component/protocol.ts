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
  mergeCheckpointManifestValidator,
  mergeEffectValidator,
  failureSettlementInputValidator,
  fileInputValidator,
  pullChangeValidator,
  pullMergeValidator,
  revisionInputValidator,
  revisionKey,
  rowInputValidator,
  settlementValidator,
} from "./model";
import schema from "./schema";
import { read as readTime } from "./time";
import { bytesHash, hashDocument, hashValue } from "../lib/hash";
import { CURRENT_WIRE_CONTRACT_ID, currentRuntime } from "../contract/wire";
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
type MergeField = DataModel["fields"]["document"];
type MergePayload = DataModel["effects"]["document"];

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

type Settlement = Infer<typeof settlementValidator>;
type MergeEffect = Infer<typeof mergeEffectValidator>;
type MergeIntent = MergeEffect["intent"];

const mutation: MutationBuilder<DataModel, "public"> = mutationGeneric;
const query: QueryBuilder<DataModel, "public"> = queryGeneric;
const internalMutation: MutationBuilder<DataModel, "internal"> = internalMutationGeneric;
const internalQuery: QueryBuilder<DataModel, "internal"> = internalQueryGeneric;
const internalAction: ActionBuilder<DataModel, "internal"> = internalActionGeneric;

/**
 * A cursor on the wire is the effect's commit timestamp spelled as a fixed-width decimal, so the
 * strings a replica holds order the way the timestamps do.
 */
const CURSOR_DIGITS = 20;
const cursorWire = (cursor: bigint): string => cursor.toString().padStart(CURSOR_DIGITS, "0");
const cursorParse = (cursor: string): bigint => {
  if (!/^[0-9]{20}$/.test(cursor)) throw new Error("merge cursor is not a commit timestamp.");
  return BigInt(cursor);
};
/** Every group placed at a multiple of this height asks the deployment to fold the field. */
const FOLD_EVERY_HEIGHT = 32n;
const MAX_WITNESS_TAIL = 256;
const MAX_CHANGES = 1_024;
const MAX_FILES = 1_024;
const MAX_ROWS = 1_024;
const MAX_MERGE_PAYLOAD_BYTES = 1_048_576;
const MAX_PULL_MERGE_PAYLOADS = 512;
const MAX_PULL_CHECKPOINT_CHUNKS = 16;
const MAX_MERGE_FIELDS_PER_ROW = 64;
const SEED_ACTOR = "73656564000000000000000000000001";
const MAX_MATERIALIZE_ROWS = 128;
const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
const CONVEX_TRANSACTION_BYTES = 16 * 1024 * 1024;
const MERGE_SOURCE_BYTES = (CONVEX_TRANSACTION_BYTES * 3) / 4;
const MERGE_EFFECT_ACCOUNTING_BYTES = 1024;
const CONVEX_ARRAY_ELEMENTS = 8192;
const MAX_MERGE_WITNESSES = CONVEX_ARRAY_ELEMENTS;
const MAX_MATERIALIZE_EFFECTS = Math.min(
  MERGE_SOURCE_BYTES / MERGE_EFFECT_ACCOUNTING_BYTES,
  CONVEX_ARRAY_ELEMENTS - 1,
);
const MAX_MATERIALIZE_BYTES = MERGE_SOURCE_BYTES;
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

// A replay of an applied mutation answers with the settlement it already has, re-addressed to
// the rows the replay names, but only when the replay carries the same effects it settled.
function mutationReplaySettlement(
  settlement: Settlement,
  current: readonly MergeEffect[],
): Settlement {
  if (settlement.outcome !== "applied") return settlement;
  const acknowledgements = settlement.merge;
  const same = acknowledgements.every((acknowledgement, index) => {
    const effect = current[index];
    return (
      effect !== undefined &&
      acknowledgement.table === effect.table &&
      acknowledgement.field === effect.field &&
      acknowledgement.kind === effect.kind &&
      acknowledgement.effectId === effect.effectId &&
      acknowledgement.hash === effect.hash
    );
  });
  if (acknowledgements.length !== current.length || !same) return settlement;
  return {
    ...settlement,
    merge: acknowledgements.map((acknowledgement, index) => ({
      ...acknowledgement,
      rowId: current[index]?.rowId ?? acknowledgement.rowId,
    })),
  };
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
  /** The request this push arrived on; a later push on the same request must carry the same mutation. */
  tokenHash: v.string(),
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
    merge: v.array(mergeEffectValidator),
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
      if (request.merge.length > MAX_VERIFY_EFFECTS)
        throw new Error("Embedded commit carries too many merge effects.");
      let bytes = 0;
      const ids = new Set<string>();
      const fields = new Set<string>();
      const actors = new Set<string>();
      for (const effect of request.merge) {
        if (ids.has(effect.effectId))
          throw new Error("Embedded commit carries a duplicate merge effect ID.");
        ids.add(effect.effectId);
        fields.add(`${effect.table}\u0000${effect.rowId}\u0000${effect.field}`);
        actors.add(effect.actorId);
        bytes += effect.payload.byteLength;
      }
      if (
        bytes > MAX_MERGE_PAYLOAD_BYTES ||
        fields.size > MAX_MATERIALIZE_FIELDS ||
        actors.size > MAX_MATERIALIZE_FIELDS
      ) {
        throw new Error("Embedded commit exceeds its merge payload, field, or actor bounds.");
      }
    }

    // The fields the effects address are independent of the replay checks, so their rows are
    // read in the same round as the ledger rather than one round later, effect by effect.
    const fields = new Map<string, Promise<MergeField | null>>();
    if (request.kind === "apply") {
      for (const effect of request.merge) {
        const key = fieldKey(effect);
        if (!fields.has(key)) fields.set(key, fieldRead(ctx, effect));
      }
    }
    const [, replayPrior, logicalPrior, token] = await Promise.all([
      replicaProgress(
        ctx,
        request.identity,
        request.replicaId,
        request.commitSeq,
        request.consumedSeq,
      ),
      mutationReplayRead(ctx, request.identity, request.replayId),
      // A first attempt carries its mutation id as its replay id, and a retry only ever follows
      // a settled attempt, so the replay probe already finds any row this mutation has.
      request.replayId === request.settlement.mutationId
        ? null
        : mutationLogicalRead(ctx, request.identity, request.settlement.mutationId),
      ctx.db
        .query("replays")
        .withIndex("by_tokenhash", (q) => q.eq("tokenHash", request.tokenHash))
        .unique(),
      ...fields.values(),
    ]);
    if (token && token.fingerprint !== request.fingerprint) {
      throw new ConvexError({
        code: "EMBEDDED_REPLAY_TOKEN_REUSE",
        message: "Replay token was reused for a different mutation.",
      });
    }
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
          ? mutationReplaySettlement(replayPrior.settlement, request.merge)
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
            ? mutationReplaySettlement(logicalPrior.settlement, request.merge)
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
        new Set(request.kind === "apply" ? request.merge.map((effect) => effect.actorId) : []),
        request.verification.witnesses,
        request.changes.map(({ table, rowId }) => ({ table, rowId })),
      );
    }

    if (request.kind === "apply") {
      await mergeDetach(ctx, request.changes);
      const engines = engineCache();
      const folds = new Map<
        string,
        { fieldId: DataModel["fields"]["document"]["_id"]; epoch: number }
      >();
      const ordinals = new Map<string, number>();
      const created = new Map<string, MergeField>();
      for (const effect of request.merge) {
        const key = fieldKey(effect);
        const ordinal = ordinals.get(key) ?? 0;
        ordinals.set(key, ordinal + 1);
        const written = await mergeWrite(
          ctx,
          effect,
          ordinal,
          engines,
          request.settlement,
          request.changes,
          created.get(key) ?? (await fields.get(key)),
        );
        created.set(key, written.field);
        if (written.fold)
          folds.set(written.fieldId, { fieldId: written.fieldId, epoch: written.epoch });
      }
      for (const fold of folds.values()) {
        await ctx.scheduler.runAfter(0, internal.protocol.fold, fold);
      }
      await fileWrite(ctx, request.files);
    }
    const revisions =
      request.kind === "failure"
        ? await revisionWrite(ctx, request.settlement, request.revisions)
        : [];
    const settlement = {
      ...request.settlement,
      revisions: [...request.settlement.revisions, ...revisions],
      merge:
        request.kind === "apply"
          ? request.merge.map(({ effectId, table, rowId, field, kind, hash }) => ({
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
    if (!token) {
      await ctx.db.insert("replays", {
        tokenHash: request.tokenHash,
        fingerprint: request.fingerprint,
        replicaId: request.replicaId,
        mutationId: settlement.mutationId,
        expiresAt: readTime() + REPLAY_TTL_MS,
      });
    }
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
  if (witnesses.length > MAX_MERGE_WITNESSES) {
    throw new Error(
      `Embedded commit accepts at most ${MAX_MERGE_WITNESSES} merge witnesses; this mutation read ` +
        `${witnesses.length} collaborative fields, so read fewer per mutation or split it.`,
    );
  }
  const seen = new Set<string>();
  const targets = new Map<string, { table: string; rowId: string }>();
  for (const witness of witnesses) {
    const key = `${witness.table}\u0000${witness.rowId}\u0000${witness.field}`;
    if (seen.has(key)) throw new Error("Embedded commit carries a duplicate merge witness.");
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
      message: "An authoritative merge dependency advanced after the local mutation ran.",
      targets: correctionTargets,
    });
  }
}

async function witnessHolds(
  ctx: MutationCtx,
  field: MergeField,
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
      merge: [],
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
/** How long a request's ledger row outlives it; a retry of the request after this is a new push. */
const REPLAY_TTL_MS = 60_000;

/** Retire ledger rows past their window. Off the push path: a sweep reads the whole expired range. */
async function replayDelete(ctx: MutationCtx): Promise<void> {
  const now = readTime();
  const expired = await ctx.db
    .query("replays")
    .withIndex("by_expiresat", (q) => q.lt("expiresAt", now))
    .take(REPLAY_SWEEP_SLICE);
  for (const replay of expired) await ctx.db.delete("replays", replay._id);
}

export const pull = query({
  args: {
    runtime: runtimeValidator,
    rows: v.array(rowInputValidator),
  },
  returns: v.object({
    members: v.array(v.object({ table: v.string(), rowId: v.string() })),
    changes: v.array(pullChangeValidator),
    merge: v.array(pullMergeValidator),
  }),
  handler: async (ctx, args) => {
    if (args.rows.length > MAX_ROWS) {
      throw new Error("Embedded pull exceeds its bounded row window.");
    }
    currentRuntime(args.runtime);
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
        plainHash: await hashDocument(row.fields, row.mergeFields),
        table: row.table,
        rowId: row.rowId,
        fields: row.fields,
      })),
    );
    return {
      members,
      changes,
      merge: await mergeRead(ctx, args.rows),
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
      MAX_PULL_MERGE_PAYLOADS,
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
      checkpoint: mergeCheckpointManifestValidator,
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
    const page = await effectPageRead(ctx, field, floor, MAX_PULL_MERGE_PAYLOADS);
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
      throw new Error("merge checkpoint chunk cursor is invalid.");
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
      throw new Error("merge materialization exceeds its row bound.");
    let requestedFields = 0;
    for (const request of requests.values()) requestedFields += request.fields.size;
    if (requestedFields > MAX_MATERIALIZE_FIELDS)
      throw new Error("merge materialization exceeds its field bound; fields count per row.");
    const orderedRequests = [...requests.values()];
    const fieldRows = await Promise.allSettled(
      orderedRequests.map((request) =>
        ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", request.table).eq("rowId", request.rowId),
          )
          .take(MAX_MERGE_FIELDS_PER_ROW + 1),
      ),
    );
    const resolvedFieldRows = fieldRows.map((fieldRow) => {
      if (fieldRow.status === "rejected") throw fieldRow.reason;
      if (fieldRow.value.length > MAX_MERGE_FIELDS_PER_ROW)
        throw new Error("merge materialization row has too many fields.");
      return fieldRow.value;
    });
    // Every field is read at once and the row budget is settled afterwards: a list result
    // re-executes on any listed row's change, and reading its fields one after another would
    // charge a database round trip per field to every re-execution. Each read is still bounded
    // by the one-field caps, so the budget's refusals hold; only the order they are found in
    // differs.
    const engines = engineCache();
    const materializedRows = await Promise.all(
      resolvedFieldRows.map(async (rows, index) => {
        const request = orderedRequests[index];
        if (request === undefined) throw new Error("merge materialization lost a request.");
        const fields = rows.filter((field) => !field.detached && request.fields.has(field.field));
        const materialized = await Promise.all(
          fields.map((field) => fieldMaterialize(ctx, field, engines())),
        );
        return {
          request,
          materialized: fields.map((field, at) => [field, materialized[at]] as const),
        };
      }),
    );
    let remainingEffects = MAX_MATERIALIZE_EFFECTS;
    let remainingBytes = MAX_MATERIALIZE_BYTES;
    let remainingReadBytes = MAX_MATERIALIZE_BYTES;
    const result: Array<{ table: string; rowId: string; values: Record<string, unknown> }> = [];
    for (const { request, materialized } of materializedRows) {
      const values: Record<string, unknown> = {};
      for (const [field, entry] of materialized) {
        if (entry === undefined) continue;
        remainingEffects -= entry.effects;
        remainingBytes -= entry.bytes;
        remainingReadBytes -= entry.readBytes;
        if (remainingEffects < 0)
          throw new Error(
            "merge materialization exhausted its row effect budget across the requested fields; materialize fewer fields per read.",
          );
        if (remainingBytes < 0 || remainingReadBytes < 0)
          throw new Error(
            "merge materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.",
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
  // Progress alone (no seenSeq) can only move a replica that already exists, and it cannot
  // consume past what that replica has seen.
  const progress =
    seenSeq === undefined
      ? replica === null
        ? undefined
        : { seen: replica.seenSeq, acknowledged: minInt64(consumedSeq, replica.seenSeq) }
      : { seen: maxInt64(replica?.seenSeq, seenSeq), acknowledged: consumedSeq };
  if (progress === undefined) return null;
  const nextSeen = progress.seen;
  const nextConsumed = maxInt64(replica?.consumedSeq, progress.acknowledged);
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

async function mergeRead(
  ctx: QueryCtx,
  rows: Array<{ table: string; rowId: string; mergeFields: string[]; disclosedFields?: string[] }>,
) {
  const result: Array<{
    table: string;
    rowId: string;
    field: string;
    kind: "text" | "count" | "doc" | "set";
    epoch: number;
    lazy?: true;
    checkpoint?: { id: string; epoch: number; bytes: number; hash: string; throughCursor?: string };
    latestCursor?: string;
    recent?: {
      after: string | null;
      effects: Array<{ effectId: string; cursor: string; bytes: ArrayBuffer; hash: string }>;
    };
  }> = [];
  for (const row of rows) {
    if (row.mergeFields.length > MAX_MERGE_FIELDS_PER_ROW) {
      throw new Error(
        `Embedded pull accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
      );
    }
  }
  const fields = await Promise.all(
    rows.flatMap((row) =>
      row.mergeFields.map(async (fieldName) => {
        const field = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", row.table).eq("rowId", row.rowId).eq("field", fieldName),
          )
          .unique();
        if (!field || field.detached) return undefined;
        if (row.disclosedFields !== undefined && !row.disclosedFields.includes(fieldName)) {
          return { field, lazy: true as const };
        }
        const [checkpoint, tail] = await Promise.all([
          readyCheckpointRead(ctx, field),
          recentTailRead(ctx, field),
        ]);
        return { field, lazy: undefined, checkpoint, ...tail };
      }),
    ),
  );
  for (const entry of fields) {
    if (entry === undefined) continue;
    const { field } = entry;
    const address = {
      table: field.table,
      rowId: field.rowId,
      field: field.field,
      kind: field.kind,
      epoch: field.epoch,
    };
    if (entry.lazy) {
      result.push({ ...address, lazy: true });
      continue;
    }
    const { checkpoint, latestCursor, recent } = entry;
    const manifest = checkpoint === undefined ? undefined : checkpointWire(checkpoint);
    result.push({
      ...address,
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
function appliedCursor(effect: MergePayload): bigint {
  // A read never sees the placeholder: it resolves when the appending mutation commits, and a
  // read runs in another transaction.
  if (effect.state !== "applied" || typeof effect.appendCursor !== "bigint") {
    throw new Error("merge causal log contains an uncommitted effect.");
  }
  return effect.appendCursor;
}

function appliedEffectWire(effect: MergePayload) {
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
  field: MergeField,
  after: bigint | undefined,
  limit: number,
): Promise<{ effects: MergePayload[]; continueCursor: bigint | undefined }> {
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
  const last = effects.at(-1);
  const next = page[limit];
  if (last === undefined || next === undefined) return { effects, continueCursor: undefined };
  const cursor = appliedCursor(last);
  if (appliedCursor(next) === cursor) {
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

/**
 * The newest applied effects carried on the pull result. Every subscriber's re-execution reads
 * the whole window, so it is sized for a replica a few keystrokes behind — the common case while
 * two editors type — and a replica further behind fetches its tail once instead.
 */
const RECENT_TAIL_EFFECTS = 8;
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
  field: MergeField,
): Promise<{ latestCursor?: string; recent?: RecentTail }> {
  const tail = () =>
    ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .order("desc");
  // One read serves both the field's cursor and its window: the newest effect heads the page,
  // and a quiet field's page costs the same as its head alone.
  const newest = await tail().take(RECENT_TAIL_EFFECTS + 1);
  const latest = newest[0];
  if (latest === undefined) return {};
  const latestCursor = cursorWire(appliedCursor(latest));
  if (readTime() - latest._creationTime > RECENT_TAIL_ACTIVE_MS) return { latestCursor };
  let window: MergePayload[] = [];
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
  field: MergeField,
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
  field: MergeField,
  throughCursor: bigint | undefined,
  effectBudget: number,
  byteBudget: number,
  readBudget: number,
  byteError: string,
): Promise<{ effects: MergePayload[]; readBytes: number }> {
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
  const readBytes = page.page.reduce((total, effect) => total + getDocumentSize(effect), 0);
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
  field: MergeField,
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
      merge: v.array(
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
        const merge = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", address.table).eq("rowId", address.rowId),
          )
          .take(MAX_MERGE_FIELDS_PER_ROW + 1);
        if (merge.length > MAX_MERGE_FIELDS_PER_ROW) {
          throw new Error(
            `Embedded witness read accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
          );
        }
        return {
          table: address.table,
          rowId: address.rowId,
          merge: await Promise.all(
            merge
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

/**
 * Detach the collaborative fields of rows a hosted mutation deleted outside a replay.
 *
 * A replayed commit detaches as part of `commit`; a mutation invoked on the deployment directly
 * has no commit, so the app wrapper reports its deletions here. Detaching is the same either way:
 * the history stays for the revisions that reference it until the app removes it.
 */
export const detach = mutation({
  args: {
    rows: v.array(v.object({ table: v.string(), rowId: v.string() })),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    if (args.rows.length > MAX_CHANGES) {
      throw new Error(`Embedded detach accepts at most ${MAX_CHANGES} rows.`);
    }
    await mergeDetach(
      ctx,
      args.rows.map((row) => ({ op: "del" as const, ...row })),
    );
    return null;
  },
});

async function mergeDetach(
  ctx: MutationCtx,
  changes: Array<{ op: "put" | "del"; table: string; rowId: string }>,
): Promise<void> {
  for (const change of changes) {
    if (change.op !== "del") continue;
    const mergeFields = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", change.table).eq("rowId", change.rowId),
      )
      .take(MAX_MERGE_FIELDS_PER_ROW + 1);
    if (mergeFields.length > MAX_MERGE_FIELDS_PER_ROW) {
      throw new Error(
        `Embedded delete accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
      );
    }
    for (const field of mergeFields) {
      if (!field.detached) {
        await ctx.db.patch("fields", field._id, {
          detached: true,
          updatedAt: readTime(),
        });
      }
    }
  }
}

function fieldKey(effect: { table: string; rowId: string; field: string }): string {
  return `${effect.table}\u0000${effect.rowId}\u0000${effect.field}`;
}

function fieldRead(
  ctx: QueryCtx | MutationCtx,
  effect: { table: string; rowId: string; field: string },
): Promise<MergeField | null> {
  return ctx.db
    .query("fields")
    .withIndex("by_table_and_rowid_and_field", (q) =>
      q.eq("table", effect.table).eq("rowId", effect.rowId).eq("field", effect.field),
    )
    .unique();
}

async function mergeWrite(
  ctx: MutationCtx,
  effect: Infer<typeof mergeEffectValidator>,
  ordinal: number,
  engine: () => FieldEngine,
  settlement?: {
    mutationId: string;
    inserts: readonly { ordinal: number; table: string; id: string }[];
  },
  targets: readonly { table: string; rowId: string }[] = [],
  found?: MergeField | null,
): Promise<{ fieldId: MergeField["_id"]; epoch: number; fold: boolean; field: MergeField }> {
  if (
    effect.effectId.length === 0 ||
    effect.payload.byteLength === 0 ||
    effect.payload.byteLength > MAX_MERGE_PAYLOAD_BYTES
  ) {
    throw new Error(`merge payload must contain 1-${MAX_MERGE_PAYLOAD_BYTES} bytes.`);
  }
  if (effect.hash !== (await bytesHash(effect.payload))) {
    throw new Error("merge effect hash does not match its causal bytes.");
  }
  if (
    !/^[0-9a-f]{32}$/.test(effect.actorId) ||
    effect.actorId === "00000000000000000000000000000000"
  ) {
    throw new Error("merge actor ID must be a nonzero lowercase 32-hex string.");
  }
  const { intent } = effect;
  const initialize = intent.op === "initialize";
  if (initialize && effect.actorId !== SEED_ACTOR) {
    throw new Error("merge initialization must use the reserved seed actor.");
  }
  let field = found === undefined ? await fieldRead(ctx, effect) : found;
  if (field && (field.kind !== effect.kind || field.detached)) {
    throw new Error("merge field kind or epoch does not match the active field.");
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
    if (!field) throw new Error("Created merge field was not readable.");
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
      throw new Error("merge effect ID was reused with different causal bytes.");
    }
    return { fieldId: field._id, epoch: field.epoch, fold: false, field };
  }
  if (!("frames" in placement)) throw placement.error;
  await ctx.db.insert("effects", {
    ...effectColumns(effect),
    state: "applied",
    fieldId: field._id,
    epoch: field.epoch,
    appendCursor: ctx.db.vars.commitTs,
    ordinal,
  });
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
    field,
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
  field: MergeField,
  effect: Infer<typeof mergeEffectValidator>,
  intent: MergeIntent,
  engine: () => FieldEngine,
  targets: readonly { table: string; rowId: string }[],
): Promise<Array<{ groupId: string; height: bigint }>> {
  if (intent.op === "merge") {
    if (intent.updateHash !== effect.hash) {
      throw new Error("merge causal bytes do not match the application-authorized intent.");
    }
    if (effect.actorId === SEED_ACTOR) {
      throw new Error("merge structural update cannot be authored by the seed actor.");
    }
    let frames;
    try {
      frames = decodeUpdate(new Uint8Array(effect.payload));
    } catch {
      throw new Error("merge causal bytes do not match the application-authorized intent.");
    }
    if (
      frames.length === 0 ||
      frames.some((frame) => frame.decoded.group.actorId !== effect.actorId)
    ) {
      throw new Error("merge causal bytes do not match the application-authorized intent.");
    }
    const placement = await placeUpdate(ctx, field, frames);
    if (placement.kind === "deferred") throw deferredContext(targets);
    if (placement.kind === "refused") {
      throw new Error(`merge causal bytes do not stand on this field: ${placement.reason}.`);
    }
    return placement.frames.map(({ groupId, height }) => ({ groupId, height }));
  }
  const verifier = engine();
  await effectVerify(ctx, field, effect, verifier, targets);
  const placed = verifier.placed();
  if (placed === undefined) {
    throw new Error("merge intent-derived group was admitted without a placement.");
  }
  return [placed];
}

function deferredContext(targets: readonly { table: string; rowId: string }[]): ConvexError<Value> {
  // The group stands on an earlier push of its own author that this deployment has not applied.
  // That push is retained at the replica's queue front, so this one is retried behind it.
  return new ConvexError({
    code: "EMBEDDED_REBASE",
    message: "A merge group stands on causal history the deployment has not applied yet.",
    targets: targets.map(({ table, rowId }) => ({ table, rowId })),
  });
}

function effectColumns(effect: Parameters<typeof mergeWrite>[1]) {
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

function bytesEqual(left: ArrayBuffer, right: ArrayBuffer): boolean {
  if (left.byteLength !== right.byteLength) return false;
  const a = new Uint8Array(left);
  const b = new Uint8Array(right);
  return a.every((byte, index) => byte === b[index]);
}

function effectMatches(row: MergePayload, effect: Parameters<typeof mergeWrite>[1]): boolean {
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
  field: MergeField,
  effect: {
    actorId: string;
    kind: "text" | "count" | "doc" | "set";
    payload: ArrayBuffer;
    intent: MergeIntent;
  },
  engine: FieldEngine,
  targets: readonly { table: string; rowId: string }[],
): Promise<VerifiedBase> {
  const sources: ArrayBuffer[] = [];
  const initialize = effect.intent.op === "initialize";
  const checkpoint = await readyCheckpointRead(ctx, field);
  const blobId = checkpoint?.blobId;
  const [chunks, effects] = await Promise.all([
    blobId
      ? ctx.db
          .query("chunks")
          .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
          .take(MAX_VERIFY_CHECKPOINT_CHUNKS + 1)
      : [],
    effectTailRead(ctx, field, checkpoint?.throughCursor, MAX_VERIFY_EFFECTS + 1),
  ]);
  if (chunks.length > MAX_VERIFY_CHECKPOINT_CHUNKS)
    throw new Error("merge verification checkpoint exceeds its bounded source.");
  if (chunks.length > 0) sources.push(checkpointJoin(chunks));
  const checkpointBytes = sources.reduce((total, source) => total + source.byteLength, 0);
  const checkpointClock =
    checkpoint?.clock === undefined ? undefined : clockDecode(checkpoint.clock);
  if (effects.length > MAX_VERIFY_EFFECTS) {
    throw new Error("merge verification history exceeds its bounded source.");
  }
  if (initialize && (checkpoint !== undefined || effects.length !== 0)) {
    throw new Error("merge initialization requires an empty causal base.");
  }
  sources.push(...effects.map((entry) => entry.bytes));
  const bytes = sources.reduce(
    (total, source) => total + source.byteLength,
    effect.payload.byteLength,
  );
  if (bytes > MAX_VERIFY_BYTES) {
    throw new Error("merge verification bytes exceed the bounded source.");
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
      throw new Error("merge causal bytes do not match the application-authorized intent.");
    case "deferred":
      // The group stands on an earlier push of its own author that this deployment held back.
      // That push is retained at the replica's queue front, so this one is retried behind it.
      throw new ConvexError({
        code: "EMBEDDED_REBASE",
        message: "A merge group stands on causal history the deployment has not applied yet.",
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
    const folded = await fieldStateFold(
      ctx,
      field,
      { chunks: MAX_VERIFY_CHECKPOINT_CHUNKS, effects: MAX_VERIFY_EFFECTS },
      foldDue,
    );
    if (
      folded.bytes === null ||
      folded.through === undefined ||
      folded.through === checkpoint?.throughCursor
    )
      return null;
    return {
      bytes: folded.bytes.buffer,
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
    throw new Error("merge checkpoint blob is incomplete.");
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
  field: MergeField,
  engine: FieldEngine,
  effectBudget = MAX_VERIFY_EFFECTS,
  byteBudget = MAX_VERIFY_BYTES,
  readBudget = MAX_VERIFY_BYTES,
): Promise<{ value: unknown; bytes: number; readBytes: number; effects: number }> {
  const sources: ArrayBuffer[] = [];
  const checkpoint = await readyCheckpointRead(ctx, field);
  const blobId = checkpoint?.blobId;
  if (blobId) {
    const chunkBudget = Math.min(
      MAX_VERIFY_CHECKPOINT_CHUNKS,
      Math.ceil(Math.min(byteBudget, readBudget) / WIRE_BLOB_CHUNK_BYTES),
    );
    const chunks = await ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(chunkBudget + 1);
    if (chunks.length > chunkBudget)
      throw new Error(
        chunkBudget === MAX_VERIFY_CHECKPOINT_CHUNKS
          ? "merge materialization checkpoint exceeds its byte bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value."
          : "merge materialization exhausted its row byte budget before this field's checkpoint; materialize fewer fields per read.",
      );
    sources.push(checkpointJoin(chunks));
  }
  const checkpointBytes = sources.reduce((total, source) => total + source.byteLength, 0);
  const checkpointClock =
    checkpoint?.clock === undefined ? undefined : clockDecode(checkpoint.clock);
  const byteError =
    checkpointBytes > byteBudget
      ? "merge materialization checkpoint bytes exceed their bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value."
      : byteBudget === MAX_VERIFY_BYTES && readBudget === MAX_VERIFY_BYTES
        ? "merge materialization bytes exceed their bound for one field."
        : "merge materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.";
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
        ? "merge materialization exceeds its effect bound for one field."
        : "merge materialization exhausted its row effect budget across the requested fields; materialize fewer fields per read.",
    );
  const tail = tailRead.effects.filter(
    (effect) => effect.state === "applied" && effect.appendCursor !== undefined,
  );
  sources.push(...tail.map((effect) => effect.bytes));
  const bytes = sources.reduce((total, source) => total + source.byteLength, 0);
  if (bytes > byteBudget) {
    throw new Error(
      checkpointBytes > byteBudget
        ? "merge materialization checkpoint bytes exceed their bound; a checkpoint cannot shrink, so read this field alone or reduce the stored value."
        : byteBudget === MAX_VERIFY_BYTES
          ? "merge materialization bytes exceed their bound for one field."
          : "merge materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.",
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

function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

export async function replayTokenHash(requestId: string, functionName: string): Promise<string> {
  return await hashValue({ requestId, functionName });
}
