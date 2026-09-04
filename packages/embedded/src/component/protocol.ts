import type {
  DataModelFromSchemaDefinition,
  GenericMutationCtx,
  GenericQueryCtx,
  MutationBuilder,
  QueryBuilder,
} from "convex/server";
import { mutationGeneric, queryGeneric } from "convex/server";
import { ConvexError, v } from "convex/values";
import type { Infer } from "convex/values";

import {
  mutationIdentityMatches,
  mutationReplayMatches,
  mutationReplaySettlement,
} from "./compatibility";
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
import schema from "./schema";
import { read as readTime } from "./time";
import { bytesHash, hashDocument, hashValue } from "../lib/hash";
import {
  EMBEDDED_CLIENT_RETIRED,
  EMBEDDED_PROTOCOL_MISMATCH,
  CURRENT_WIRE_CONTRACT_ID,
  isWireContractId,
} from "../contract/wire";
import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../contract/generated";
import { checkpointRemove, readyCheckpointRead } from "./crdt/field";
import { instantiateLoro } from "./crdt/loro";
import { instantiateScalar } from "./crdt/scalar";
import { instantiateVerify } from "./crdt/verify";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type MutationCtx = GenericMutationCtx<DataModel>;
type QueryCtx = GenericQueryCtx<DataModel>;
type CrdtField = DataModel["crdtFields"]["document"];
type CrdtPayload = DataModel["crdtPayloads"]["document"];

const mutation = mutationGeneric as MutationBuilder<DataModel, "public">;
const query = queryGeneric as QueryBuilder<DataModel, "public">;
const MAX_CHANGES = 1_024;
const MAX_FILES = 1_024;
const MAX_ROWS = 1_024;
const MAX_CRDT_PAYLOAD_BYTES = 1_048_576;
const MAX_PULL_CRDT_PAYLOADS = 512;
const MAX_PULL_CHECKPOINT_CHUNKS = 16;
const MAX_CRDT_FIELDS_PER_ROW = 64;
const SEED_PEER = "18446744073709551614";
const MAX_MATERIALIZE_ROWS = 128;
const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
const CONVEX_TRANSACTION_BYTES = 16 * 1024 * 1024;
// Keep one quarter for Convex document/query overhead and the materialized return value.
const CRDT_SOURCE_BYTES = (CONVEX_TRANSACTION_BYTES * 3) / 4;
const CRDT_EFFECT_ACCOUNTING_BYTES = 1024;
const CONVEX_ARRAY_ELEMENTS = 8192;
// Witnesses cross the component boundary flattened into one argument array, so Convex's element
// cap — not rows times fields — is the real bound.
const MAX_CRDT_WITNESSES = CONVEX_ARRAY_ELEMENTS;
const MAX_MATERIALIZE_EFFECTS = Math.min(
  CRDT_SOURCE_BYTES / CRDT_EFFECT_ACCOUNTING_BYTES,
  CONVEX_ARRAY_ELEMENTS - 1,
);
const MAX_MATERIALIZE_BYTES = CRDT_SOURCE_BYTES;
// A device can only outrun its own settlements by the pushes it keeps in flight, so a tail longer
// than this was not authored between the witness and this commit and must rebase regardless.
const MAX_WITNESS_TAIL = 256;
const MAX_REPLAY_REVISION_CHECKPOINTS = 128;
const MAX_REPLAY_REVISION_FIELDS = 1_024;
const MAX_REPLAY_REVISION_BYTES = 1_048_576;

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
  clientId: v.string(),
  replayId: v.string(),
  fingerprint: v.string(),
  logicalFingerprint: v.string(),
  runtime: runtimeValidator,
  acknowledgeReplayId: v.optional(v.string()),
  identity: v.optional(v.string()),
};
const correctionTargetValidator = v.object({ table: v.string(), rowId: v.string() });
const verificationValidator = v.union(
  v.object({ kind: v.literal("ready"), witnesses: v.array(witnessValidator) }),
  v.object({ kind: v.literal("conflict"), targets: v.array(correctionTargetValidator) }),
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
      const peers = new Set<string>();
      for (const effect of request.crdt) {
        if (ids.has(effect.effectId))
          throw new Error("Embedded commit carries a duplicate CRDT effect ID.");
        ids.add(effect.effectId);
        fields.add(`${effect.table}\u0000${effect.rowId}\u0000${effect.field}`);
        peers.add(effect.peerId);
        bytes += effect.payload.byteLength;
      }
      if (
        bytes > MAX_CRDT_PAYLOAD_BYTES ||
        fields.size > MAX_MATERIALIZE_FIELDS ||
        peers.size > MAX_MATERIALIZE_FIELDS
      ) {
        throw new Error("Embedded commit exceeds its CRDT payload, field, or peer bounds.");
      }
    }

    await clientWrite(ctx, request.clientId, request.runtime, request.identity);

    const replayPrior = await mutationReplayRead(ctx, request.identity, request.replayId);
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

    const logicalPrior = await mutationLogicalRead(
      ctx,
      request.identity,
      request.settlement.mutationId,
    );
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
        });
      }
      await witnessAssert(
        ctx,
        request.clientId,
        request.verification.witnesses,
        request.changes.map(({ table, rowId }) => ({ table, rowId })),
      );
    }

    if (request.acknowledgeReplayId) {
      await acknowledgeWrite(ctx, request.acknowledgeReplayId, request.identity);
    }

    const appendCursors = new Map<string, string>();
    if (request.kind === "apply") {
      await crdtDetach(ctx, request.changes);
      const verifiers = verifierCache();
      // Keep a quarter for the effect payloads and document rows this push has still to write, so a
      // fold can never consume the headroom the write it rode in on depends on.
      const headroom = (await ctx.meta.getTransactionMetrics()).bytesWritten.remaining;
      const foldBudget = { bytes: Math.floor((headroom * 3) / 4) };
      // A batch re-verifies the same field once per effect, so only its last effect may fold: an
      // earlier fold would rewrite the whole checkpoint again for every effect still to come.
      const lastOfField = new Map<string, string>();
      for (const effect of request.crdt) {
        lastOfField.set(`${effect.table} ${effect.rowId} ${effect.field}`, effect.effectId);
      }
      for (const effect of request.crdt) {
        const initialize = (effect.intent as { op?: unknown }).op === "initialize";
        const verifier = verifiers(crdtArtifact(effect.kind, "verify", initialize));
        const foldable =
          lastOfField.get(`${effect.table} ${effect.rowId} ${effect.field}`) === effect.effectId;
        appendCursors.set(
          effect.effectId,
          await crdtWrite(
            ctx,
            request.clientId,
            effect,
            verifier,
            foldable ? foldBudget : undefined,
            request.replayId,
          ),
        );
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
          ? request.crdt.map(({ effectId, table, rowId, field, kind, hash }) => {
              const cursor = appendCursors.get(effectId);
              if (cursor === undefined)
                throw new Error("CRDT effect was committed without an append cursor.");
              return { effectId, table, rowId, field, kind, hash, cursor };
            })
          : [],
      authoritative: request.changes.map(authoritativeChange),
    };
    if (settlement.outcome === "rebase") return settlement;
    const settledAt = readTime();
    await ctx.db.insert("mutations", {
      clientId: request.clientId,
      mutationId: settlement.mutationId,
      replayId: request.replayId,
      fingerprint: request.fingerprint,
      logicalFingerprint: request.logicalFingerprint,
      settlement,
      settledAt,
      ...(request.identity === undefined ? {} : { identity: request.identity }),
    });
    return settlement;
  },
});

async function witnessAssert(
  ctx: MutationCtx,
  clientId: string,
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
  const peers = clientPeers(await clientRead(ctx, clientId));
  for (const witness of witnesses) {
    const key = `${witness.table}\u0000${witness.rowId}\u0000${witness.field}`;
    if (seen.has(key)) throw new Error("Embedded commit carries a duplicate CRDT witness.");
    seen.add(key);
    const current = await ctx.db
      .query("crdtFields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", witness.table).eq("rowId", witness.rowId).eq("field", witness.field),
      )
      .unique();
    const active = current && !current.detached ? current : null;
    const matches = active
      ? active.epoch === witness.epoch &&
        ((await latestCursorRead(ctx, active)) === witness.cursor ||
          (await tailIsSelfAuthored(ctx, active, witness.cursor, peers)))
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

/**
 * The device's accepted cursor lags its own unsettled effects. It applies an effect locally before
 * it pushes, but the append cursor is assigned by the server and only reaches the device with that
 * push's settlement, so a mutation that runs in between witnesses a cursor from before its own
 * earlier edit. Those effects are still part of the base this witness describes, and the log they
 * extend is the same one the device holds; only an append the device did not author moved the base
 * out from under it. `SEED_PEER` counts as self-authored because genesis is derived deterministically
 * from the insert value every device already agrees on. The byte-exact re-derivation in
 * `effectVerify` remains the authority on whether the tail is also in the order the device derived.
 *
 * `peers` is the client's whole registered set, not one peer: a structural effect is authored by
 * an application-owned document under its own peer, and comparing against the device peer alone
 * would make a client's own structural tail look foreign and rebase it against itself.
 */
async function tailIsSelfAuthored(
  ctx: MutationCtx,
  field: CrdtField,
  cursor: string | undefined,
  peers: Set<string>,
): Promise<boolean> {
  const tail = await effectTailRead(ctx, field, cursor, MAX_WITNESS_TAIL + 1);
  if (tail.length > MAX_WITNESS_TAIL) return false;
  return tail.every((effect) => effect.peerId === SEED_PEER || peers.has(effect.peerId));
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

export const settlementRead = query({
  args: { clientId: v.string(), mutationId: v.string() },
  returns: v.union(
    v.object({ fingerprint: v.string(), settlement: settlementValidator }),
    v.null(),
  ),
  handler: async (ctx, args) => {
    const row = await ctx.db
      .query("mutations")
      .withIndex("by_clientid_and_mutationid", (q) =>
        q.eq("clientId", args.clientId).eq("mutationId", args.mutationId),
      )
      .order("desc")
      .first();
    return row === null ? null : { fingerprint: row.fingerprint, settlement: row.settlement };
  },
});

const REPLAY_SWEEP_SLICE = 8;

export const replayWrite = mutation({
  args: {
    tokenHash: v.string(),
    kind: v.literal("push"),
    clientId: v.string(),
    identity: v.optional(v.string()),
    requestId: v.string(),
    functionName: v.string(),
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
    acknowledgeReplayId: v.optional(v.string()),
    expiresAt: v.number(),
  },
  returns: v.union(settlementValidator, v.null()),
  handler: async (ctx, args) => {
    await clientWrite(ctx, args.clientId, args.runtime, args.identity);
    const effectIds = new Set<string>();
    let effectBytes = 0;
    const effectFields = new Set<string>();
    const effectPeers = new Set<string>();
    for (const effect of args.crdt) {
      if (effectIds.has(effect.effectId))
        throw new Error("Replay carries a duplicate CRDT effect ID.");
      effectIds.add(effect.effectId);
      effectBytes += effect.payload.byteLength;
      effectFields.add(`${effect.table}\u0000${effect.rowId}\u0000${effect.field}`);
      effectPeers.add(effect.peerId);
    }
    if (
      args.crdt.length > MAX_VERIFY_EFFECTS ||
      effectBytes > MAX_CRDT_PAYLOAD_BYTES ||
      effectFields.size > MAX_MATERIALIZE_FIELDS ||
      effectPeers.size > MAX_MATERIALIZE_FIELDS
    )
      throw new Error("Replay exceeds its CRDT bounds.");
    await replayDelete(ctx);
    const replaySettled = await mutationReplayRead(ctx, args.identity, args.replayId);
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
    const logicalSettled = await mutationLogicalRead(ctx, args.identity, args.mutationId);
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
      .withIndex("by_clientid_and_requestid_and_functionname", (q) =>
        q
          .eq("clientId", args.clientId)
          .eq("requestId", args.requestId)
          .eq("functionName", args.functionName),
      )
      .unique();
    if (prior) {
      if (
        prior.mutationId !== args.mutationId ||
        prior.replayId !== args.replayId ||
        prior.fingerprint !== args.fingerprint ||
        prior.logicalFingerprint !== args.logicalFingerprint
      ) {
        throw new ConvexError({
          code: "EMBEDDED_REPLAY_TOKEN_REUSE",
          message: "Replay token was reused for a different mutation.",
        });
      }
      return null;
    }
    const foreign = await ctx.db
      .query("replays")
      .withIndex("by_tokenhash", (q) => q.eq("tokenHash", args.tokenHash))
      .unique();
    if (foreign) {
      throw new ConvexError({
        code: "EMBEDDED_REPLAY_TOKEN_REUSE",
        message: "Replay token was reused for a different device.",
      });
    }
    const refs = args.crdt.map(({ effectId, table, rowId, field, kind, hash, peerId, intent }) => ({
      effectId,
      table,
      rowId,
      field,
      kind,
      hash,
      peerId,
      intent,
    }));
    const revisionCheckpoints = await revisionCheckpointsStage(
      ctx,
      args.replayId,
      args.revisionCheckpoints,
    );
    for (const effect of args.crdt) await stagedEffectWrite(ctx, args.replayId, effect);
    await ctx.db.insert("replays", { ...args, crdt: refs, revisionCheckpoints });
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
    .query("crdtPayloads")
    .withIndex("by_replayid_and_effectid", (q) => q.eq("replayId", replayId))
    .take(MAX_VERIFY_EFFECTS + 1);
  if (staged.length > MAX_VERIFY_EFFECTS)
    throw new Error("Replay has too many staged CRDT effects.");
  for (const effect of staged)
    if (effect.state === "staged") await ctx.db.delete("crdtPayloads", effect._id);
}

type RevisionCheckpointInput = {
  ordinal: number;
  operation: "create" | "retain";
  table: string;
  rowId: string;
  snapshots: Array<{
    field: string;
    kind: "text" | "count" | "loro" | "set";
    bytes: ArrayBuffer;
    hash: string;
  }>;
};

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
    const staged = await ctx.db
      .query("revisionStaging")
      .withIndex("by_captureid", (q) => q.eq("captureId", captureId))
      .take(MAX_REPLAY_REVISION_FIELDS + 1);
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
        await ctx.db.insert("revisionStaging", {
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
      const staged = await ctx.db
        .query("revisionStaging")
        .withIndex("by_captureid", (q) => q.eq("captureId", checkpoint.captureId))
        .take(MAX_REPLAY_REVISION_FIELDS + 1);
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
    const staged = await ctx.db
      .query("revisionStaging")
      .withIndex("by_captureid", (q) => q.eq("captureId", checkpoint.captureId))
      .take(MAX_REPLAY_REVISION_FIELDS + 1);
    if (staged.length > MAX_REPLAY_REVISION_FIELDS) {
      throw new Error("Revision checkpoint capture has too many fields.");
    }
    for (const entry of staged) {
      await ctx.db.delete("revisionStaging", entry._id);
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
    .query("blobChunks")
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
      .query("crdtCheckpoints")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .first(),
    ctx.db
      .query("revisionCrdt")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .first(),
    ctx.db
      .query("revisionStaging")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .first(),
  ]);
  if (checkpoint || revision || staging) return;
  const blob = await ctx.db.get("blobs", blobId);
  if (!blob) return;
  const chunks = await ctx.db
    .query("blobChunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
    .take(blob.chunks + 1);
  if (chunks.length !== blob.chunks) throw new Error("Revision checkpoint blob is corrupt.");
  for (const chunk of chunks) await ctx.db.delete("blobChunks", chunk._id);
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
      clientId: v.string(),
      mutationId: v.string(),
      replayId: v.string(),
      fingerprint: v.string(),
      logicalFingerprint: v.string(),
      runtime: runtimeValidator,
      acknowledgeReplayId: v.optional(v.string()),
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
      clientId: replay.clientId,
      mutationId: replay.mutationId,
      replayId: replay.replayId,
      fingerprint: replay.fingerprint,
      logicalFingerprint: replay.logicalFingerprint,
      runtime,
      acknowledgeReplayId: replay.acknowledgeReplayId,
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
    // App-query rows are the entire plain-data source of truth. Convex reruns this query when
    // that authorized result changes, so there is no component cursor or shadow row state.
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

/**
 * Page immutable causal effects for a field. The cursor is the last effect ID, not a mutable
 * server head: concurrent appends are independent and CRDT merge order is supplied by the bytes.
 */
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
      .query("crdtFields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("field", args.field),
      )
      .unique();
    if (!field || field.detached || field.epoch !== args.epoch) return { kind: "stale" as const };
    // The index's implicit creation-time suffix is monotonic across committed appends. Do not
    // page by client effectId: it is an idempotency key, not an ordering key.
    const page = await ctx.db
      .query("crdtPayloads")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
        const range = q.eq("fieldId", field._id).eq("epoch", field.epoch);
        return args.cursor === null ? range : range.gt("appendCursor", args.cursor);
      })
      .order("asc")
      .take(MAX_PULL_CRDT_PAYLOADS + 1);
    const effects = page.slice(0, MAX_PULL_CRDT_PAYLOADS);
    if (effects.some((effect) => effect.state !== "applied" || effect.appendCursor === undefined)) {
      throw new Error("CRDT causal log contains an uncommitted effect.");
    }
    const last = effects.at(-1);
    return {
      effects: effects.map(({ effectId, appendCursor, bytes, hash }) => ({
        effectId,
        cursor: appendCursor!,
        bytes,
        hash,
      })),
      continueCursor: page.length > effects.length && last ? (last.appendCursor ?? null) : null,
      isDone: page.length <= effects.length,
    };
  },
});

export const checkpointRead = query({
  args: {
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    checkpointId: v.id("crdtCheckpoints"),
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
    const checkpoint = await ctx.db.get("crdtCheckpoints", args.checkpointId);
    if (
      !checkpoint ||
      checkpoint.state !== "ready" ||
      !checkpoint.blobId ||
      checkpoint.epoch !== args.epoch
    )
      return { kind: "stale" as const };
    const field = await ctx.db.get("crdtFields", checkpoint.fieldId);
    if (
      !field ||
      field.detached ||
      field.table !== args.table ||
      field.rowId !== args.rowId ||
      field.field !== args.field ||
      field.epoch !== args.epoch
    )
      return { kind: "stale" as const };
    const blob = await ctx.db.get("blobs", checkpoint.blobId);
    if (!blob || blob.state !== "ready") return { kind: "stale" as const };
    const phase = checkpointPullPhase(args.cursor);
    if (phase.kind === "chunks") {
      const page = await ctx.db
        .query("blobChunks")
        .withIndex("by_blobid_and_ordinal", (q) =>
          phase.ordinal === 0
            ? q.eq("blobId", blob._id)
            : q.eq("blobId", blob._id).gt("ordinal", phase.ordinal - 1),
        )
        .take(MAX_PULL_CHECKPOINT_CHUNKS + 1);
      const chunks = page.slice(0, MAX_PULL_CHECKPOINT_CHUNKS);
      if (chunks.some((chunk, index) => chunk.ordinal !== phase.ordinal + index))
        return { kind: "stale" as const };
      const nextOrdinal = phase.ordinal + chunks.length;
      return {
        checkpoint: {
          id: checkpoint._id,
          epoch: checkpoint.epoch,
          throughCursor: checkpoint.throughCursor,
          bytes: blob.bytes,
          hash: blob.hash,
        },
        chunks: chunks.map(({ ordinal, bytes, hash }) => ({ ordinal, bytes, hash })),
        effects: [],
        continueCursor:
          page.length > chunks.length
            ? `chunks:${nextOrdinal}`
            : `effects:${checkpoint.throughCursor ?? ""}`,
        isDone: false,
      };
    }
    const page = await ctx.db
      .query("crdtPayloads")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
        const range = q.eq("fieldId", field._id).eq("epoch", field.epoch);
        const floor = phase.cursor || checkpoint.throughCursor;
        return floor === undefined ? range : range.gt("appendCursor", floor);
      })
      .take(MAX_PULL_CRDT_PAYLOADS + 1);
    const effects = page.slice(0, MAX_PULL_CRDT_PAYLOADS);
    if (effects.some((effect) => effect.state !== "applied" || effect.appendCursor === undefined))
      throw new Error("CRDT checkpoint tail contains an uncommitted effect.");
    const last = effects.at(-1);
    return {
      checkpoint: {
        id: checkpoint._id,
        epoch: checkpoint.epoch,
        throughCursor: checkpoint.throughCursor,
        bytes: blob.bytes,
        hash: blob.hash,
      },
      chunks: [],
      effects: effects.map(({ effectId, appendCursor, bytes, hash }) => ({
        effectId,
        cursor: appendCursor!,
        bytes,
        hash,
      })),
      continueCursor: page.length > effects.length && last?.appendCursor ? last.appendCursor : null,
      isDone: page.length <= effects.length,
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
    let remainingEffects = MAX_MATERIALIZE_EFFECTS;
    let remainingBytes = MAX_MATERIALIZE_BYTES;
    const verifiers = verifierCache();
    const result: Array<{ table: string; rowId: string; values: Record<string, unknown> }> = [];
    for (const request of requests.values()) {
      const fields = await ctx.db
        .query("crdtFields")
        .withIndex("by_table_and_rowid_and_field", (q) =>
          q.eq("table", request.table).eq("rowId", request.rowId),
        )
        .take(MAX_CRDT_FIELDS_PER_ROW + 1);
      if (fields.length > MAX_CRDT_FIELDS_PER_ROW)
        throw new Error("CRDT materialization row has too many fields.");
      const values: Record<string, unknown> = {};
      for (const field of fields) {
        if (field.detached || !request.fields.has(field.field)) continue;
        const verifier = verifiers(crdtArtifact(field.kind, "materialize"));
        // Each field reads only its own post-checkpoint tail. A row-wide read would put every
        // effect ever appended to the row into the OCC read set and into the effect bound.
        const materialized = await fieldMaterialize(
          ctx,
          field,
          verifier,
          remainingEffects,
          remainingBytes,
        );
        remainingEffects -= materialized.effects;
        remainingBytes -= materialized.bytes;
        values[field.field] = materialized.value;
      }
      result.push({ table: request.table, rowId: request.rowId, values });
    }
    return result;
  },
});

export const acknowledge = mutation({
  args: { replayId: v.string(), identity: v.optional(v.string()) },
  returns: v.null(),
  handler: async (ctx, args) => {
    await acknowledgeWrite(ctx, args.replayId, args.identity);
    return null;
  },
});

async function acknowledgeWrite(
  ctx: MutationCtx,
  replayId: string,
  identity?: string,
): Promise<void> {
  const row = await mutationReplayRead(ctx, identity, replayId);
  if (!row) return;
  if (row.acknowledgedAt === undefined) {
    // Commit timestamps are assigned by Convex in this transaction. The fact lives on the exact
    // settlement row, so later rows cannot become eligible for destructive GC by accident.
    await ctx.db.patch("mutations", row._id, { acknowledgedAt: ctx.db.vars.commitTs });
  }
}

/** Mutation identity survives page, worker, and remote-client incarnations. */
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
    kind: "text" | "count" | "loro" | "set";
    epoch: number;
    checkpoint?: { id: string; epoch: number; bytes: number; hash: string; throughCursor?: string };
    latestCursor?: string;
  }> = [];
  for (const row of rows) {
    if (row.crdtFields.length > MAX_CRDT_FIELDS_PER_ROW) {
      throw new Error(
        `Embedded pull accepts at most ${MAX_CRDT_FIELDS_PER_ROW} CRDT fields per row.`,
      );
    }
    for (const fieldName of row.crdtFields) {
      const field = await ctx.db
        .query("crdtFields")
        .withIndex("by_table_and_rowid_and_field", (q) =>
          q.eq("table", row.table).eq("rowId", row.rowId).eq("field", fieldName),
        )
        .unique();
      if (!field) continue;
      if (field.detached) continue;
      const checkpoint = await readyCheckpointRead(ctx, field);
      const latestCursor = await latestCursorRead(ctx, field);
      const blob = checkpoint?.blobId ? await ctx.db.get("blobs", checkpoint.blobId) : null;
      result.push({
        table: field.table,
        rowId: field.rowId,
        field: field.field,
        kind: field.kind,
        epoch: field.epoch,
        ...(checkpoint && blob?.state === "ready"
          ? {
              checkpoint: {
                id: checkpoint._id,
                epoch: checkpoint.epoch,
                bytes: blob.bytes,
                hash: blob.hash,
                throughCursor: checkpoint.throughCursor,
              },
            }
          : {}),
        ...(latestCursor === undefined ? {} : { latestCursor }),
      });
    }
  }
  return result;
}

function effectTailRead(
  ctx: QueryCtx | MutationCtx,
  field: CrdtField,
  throughCursor: string | undefined,
  limit: number,
) {
  return ctx.db
    .query("crdtPayloads")
    .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
      throughCursor === undefined
        ? q.eq("fieldId", field._id).eq("epoch", field.epoch)
        : q.eq("fieldId", field._id).eq("epoch", field.epoch).gt("appendCursor", throughCursor),
    )
    .take(limit);
}

async function latestCursorRead(
  ctx: QueryCtx | MutationCtx,
  field: CrdtField,
): Promise<string | undefined> {
  const [latest] = await ctx.db
    .query("crdtPayloads")
    .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
      q.eq("fieldId", field._id).eq("epoch", field.epoch),
    )
    .order("desc")
    .take(1);
  return latest?.appendCursor;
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
          .query("crdtFields")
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
              .map(async (field) => ({
                field: field.field,
                epoch: field.epoch,
                cursor: await latestCursorRead(ctx, field),
              })),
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
      .query("crdtFields")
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
        await ctx.db.patch("crdtFields", field._id, {
          detached: true,
          updatedAt: readTime(),
        });
      }
    }
  }
}

async function crdtWrite(
  ctx: MutationCtx,
  clientId: string,
  effect: Infer<typeof crdtEffectValidator>,
  verifier: Verifier,
  foldBudget: FoldBudget | undefined,
  replayId?: string,
): Promise<string> {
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
  if (!/^[0-9]+$/.test(effect.peerId)) {
    throw new Error("CRDT peer ID must be a decimal u64 string.");
  }
  const initialize =
    typeof effect.intent === "object" &&
    effect.intent !== null &&
    (effect.intent as { op?: unknown }).op === "initialize";
  let peers = new Set<string>();
  if (initialize) {
    if (effect.peerId !== SEED_PEER)
      throw new Error("CRDT initialization must use the reserved peer.");
  } else {
    peers = await peerAssert(ctx, clientId, effect.peerId);
  }
  let field = await ctx.db
    .query("crdtFields")
    .withIndex("by_table_and_rowid_and_field", (q) =>
      q.eq("table", effect.table).eq("rowId", effect.rowId).eq("field", effect.field),
    )
    .unique();
  if (field && (field.kind !== effect.kind || field.detached)) {
    throw new Error("CRDT field kind or epoch does not match the active field.");
  }
  if (!field) {
    const fieldId = await ctx.db.insert("crdtFields", {
      key: JSON.stringify([effect.table, effect.rowId, effect.field]),
      table: effect.table,
      rowId: effect.rowId,
      field: effect.field,
      kind: effect.kind,
      epoch: 0,
      detached: false,
      createdAt: readTime(),
      updatedAt: readTime(),
    });
    field = await ctx.db.get("crdtFields", fieldId);
    if (!field) throw new Error("Created CRDT field was not readable.");
  }
  const prior = await ctx.db
    .query("crdtPayloads")
    .withIndex("by_fieldid_and_epoch_and_effectid", (q) =>
      q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("effectId", effect.effectId),
    )
    .unique();
  if (prior) {
    if (
      prior.state !== "applied" ||
      prior.appendCursor === undefined ||
      prior.rowId !== effect.rowId ||
      !effectMatches(prior, effect)
    ) {
      throw new Error("CRDT effect ID was reused with different causal bytes.");
    }
    return prior.appendCursor;
  }
  const base = await effectVerify(ctx, field, effect, verifier, peers);
  const staged = replayId === undefined ? null : await stagedEffectRead(ctx, replayId, effect);
  if (staged) {
    if (staged.state !== "staged" || !effectMatches(staged, effect))
      throw new Error("CRDT staged effect changed before commit.");
    const cursor = await appendCursor(ctx, field);
    // The staged row carries the client's local id; commit re-addresses it to the hosted id the
    // replay resolved, or the prior-effect idempotency check rejects every retry.
    await ctx.db.patch("crdtPayloads", staged._id, {
      state: "applied",
      fieldId: field._id,
      epoch: field.epoch,
      rowId: effect.rowId,
      appendCursor: cursor,
    });
    if (foldBudget) await tailFold(ctx, field, effect, verifier, base, foldBudget, cursor);
    return cursor;
  }
  const cursor = await appendCursor(ctx, field);
  await ctx.db.insert("crdtPayloads", {
    ...effectColumns(effect),
    state: "applied",
    fieldId: field._id,
    epoch: field.epoch,
    appendCursor: cursor,
  });
  if (foldBudget) await tailFold(ctx, field, effect, verifier, base, foldBudget, cursor);
  return cursor;
}

async function stagedEffectWrite(
  ctx: MutationCtx,
  replayId: string,
  effect: Parameters<typeof crdtWrite>[2],
): Promise<void> {
  if (effect.hash !== (await bytesHash(effect.payload)))
    throw new Error("CRDT staged effect hash does not match its causal bytes.");
  const prior = await stagedEffectRead(ctx, replayId, effect);
  if (prior) {
    if (prior.state !== "staged" || prior.rowId !== effect.rowId || !effectMatches(prior, effect))
      throw new Error("CRDT staged effect ID was reused.");
    return;
  }
  await ctx.db.insert("crdtPayloads", { ...effectColumns(effect), replayId, state: "staged" });
}

async function replayEffectsRead(ctx: MutationCtx, replay: DataModel["replays"]["document"]) {
  return await Promise.all(
    replay.crdt.map(async (ref) => {
      const effect = await ctx.db
        .query("crdtPayloads")
        .withIndex("by_replayid_and_effectid", (q) =>
          q.eq("replayId", replay.replayId).eq("effectId", ref.effectId),
        )
        .unique();
      if (
        !effect ||
        effect.state !== "staged" ||
        effect.hash !== ref.hash ||
        effect.peerId !== ref.peerId ||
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

/**
 * Identity of an effect the log already holds. `rowId` is excluded: a staged row keeps the client's
 * local id until commit re-addresses it, so each caller compares it only where it is settled.
 */
function effectColumns(effect: Parameters<typeof crdtWrite>[2]) {
  return {
    effectId: effect.effectId,
    table: effect.table,
    rowId: effect.rowId,
    field: effect.field,
    kind: effect.kind,
    peerId: effect.peerId,
    intent: effect.intent,
    bytes: effect.payload,
    hash: effect.hash,
    createdAt: readTime(),
  };
}

async function stagedEffectRead(
  ctx: MutationCtx,
  replayId: string,
  effect: Parameters<typeof crdtWrite>[2],
) {
  return await ctx.db
    .query("crdtPayloads")
    .withIndex("by_replayid_and_effectid", (q) =>
      q.eq("replayId", replayId).eq("effectId", effect.effectId),
    )
    .unique();
}

function effectMatches(row: CrdtPayload, effect: Parameters<typeof crdtWrite>[2]): boolean {
  return (
    row.hash === effect.hash &&
    row.peerId === effect.peerId &&
    row.table === effect.table &&
    row.field === effect.field &&
    row.kind === effect.kind &&
    JSON.stringify(row.intent) === JSON.stringify(effect.intent) &&
    bytesEqual(row.bytes, effect.payload)
  );
}

/** Zero-padded so lexicographic index order equals numeric order, and wide enough to stay exact. */
const APPEND_CURSOR_DIGITS = 15;

/**
 * The next append cursor for one field, derived from the immutable log's own tail rather than a
 * mutable head on `crdtFields`. `ctx.db.vars.commitTs` cannot serve here: it is a placeholder that
 * only resolves inside a `v.commitTs()` field, so stringifying it yields one constant for every
 * effect. Every append already reads this field's whole payload range in `effectVerify`, so Convex
 * serializes same-field appends and the sequence is gap-free and strictly increasing in commit order.
 */
async function appendCursor(ctx: MutationCtx, field: CrdtField): Promise<string> {
  const latest = await latestCursorRead(ctx, field);
  const previous = latest === undefined ? 0 : Number(latest);
  if (latest !== undefined && (!/^[0-9]+$/.test(latest) || !Number.isSafeInteger(previous))) {
    throw new Error("CRDT append cursor is not a decimal sequence.");
  }
  return String(previous + 1).padStart(APPEND_CURSOR_DIGITS, "0");
}

const MAX_VERIFY_EFFECTS = MAX_MATERIALIZE_EFFECTS;
const MAX_VERIFY_BYTES = MAX_MATERIALIZE_BYTES;
const MAX_VERIFY_CHECKPOINT_CHUNKS = WIRE_CHECKPOINT_MAX_BYTES / WIRE_BLOB_CHUNK_BYTES;

async function effectVerify(
  ctx: MutationCtx,
  field: CrdtField,
  effect: {
    peerId: string;
    kind: "text" | "count" | "loro" | "set";
    payload: ArrayBuffer;
    intent: unknown;
  },
  verifier: Verifier,
  peers: Set<string>,
): Promise<VerifiedBase> {
  const sources: ArrayBuffer[] = [];
  const initialize =
    typeof effect.intent === "object" &&
    effect.intent !== null &&
    (effect.intent as { op?: unknown }).op === "initialize";
  const checkpoint = await readyCheckpointRead(ctx, field);
  if (checkpoint?.blobId) {
    const chunks = await ctx.db
      .query("blobChunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", checkpoint.blobId!))
      .take(MAX_VERIFY_CHECKPOINT_CHUNKS + 1);
    if (chunks.length > MAX_VERIFY_CHECKPOINT_CHUNKS)
      throw new Error("CRDT verification checkpoint exceeds its bounded source.");
    sources.push(checkpointJoin(chunks));
  }
  const checkpointBytes = sources.reduce((total, source) => total + source.byteLength, 0);
  const effects = await effectTailRead(
    ctx,
    field,
    checkpoint?.throughCursor,
    MAX_VERIFY_EFFECTS + 1,
  );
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
  verifier.reset();
  for (const source of sources) verifier.import(source);
  // `peers` is what makes the structural check meaningful: the verifier reads the candidate's
  // authors out of the bytes and admits the span only when every one of them is a peer this client
  // registered, so no client can relay operations minted under a peer it does not own.
  const intent = new TextEncoder().encode(
    JSON.stringify({
      kind: effect.kind,
      peerId: effect.peerId,
      peers: [...peers].sort(),
      intent: effect.intent,
    }),
  );
  if (!verifier.verify(intent.buffer, effect.payload)) {
    throw new Error("CRDT causal bytes do not match the application-authorized intent.");
  }
  return {
    checkpointBytes,
    checkpointId: checkpoint?._id,
    tail: effects.length,
    tailBytes: bytes - checkpointBytes - effect.payload.byteLength,
  };
}

interface VerifiedBase {
  /** Bytes of the checkpoint those sources started from, or zero when the field has none. */
  checkpointBytes: number;
  /** The checkpoint's identity, carried so a fold can name the checkpoint it supersedes. */
  checkpointId?: DataModel["crdtCheckpoints"]["document"]["_id"];
  /** Committed effects read after that checkpoint, and their bytes. */
  tail: number;
  tailBytes: number;
}

/**
 * The push folds a field's checkpoint and tail into a new checkpoint whenever the tail has grown
 * large enough to pay for the rewrite. `effectVerify` has already read both and imported them into
 * Wasm to verify this effect, so the fold costs one export and one checkpoint write; the expensive
 * half — paging the tail back out of the database — is already spent.
 *
 * Folding at tail `k` costs `C + k*g/2` read plus `C/k` written per push, for a checkpoint of `C`
 * bytes and effects of `g` bytes. That is minimised at `k = sqrt(2C/g)`, which in the quantities
 * this transaction already holds is exactly `tailBytes * tailEffects >= 2 * checkpointBytes`.
 */
const MIN_FOLD_TAIL_EFFECTS = 4;
// The fold removes a superseded checkpoint in one pass or not at all: a partial removal would strand
// a readable checkpoint over a released blob, and the fold has no resumption path. Its blob row and
// checkpoint row accompany the chunks.
const removeRows = (chunks: number) => chunks + 2;

/** Remaining checkpoint bytes this push may rewrite, shared across every field it folds. */
interface FoldBudget {
  bytes: number;
}

function foldDue(base: VerifiedBase): boolean {
  const tail = base.tail + 1;
  if (tail < MIN_FOLD_TAIL_EFFECTS) return false;
  return base.tailBytes * tail >= 2 * base.checkpointBytes;
}

/**
 * Fold the base `verifier` already holds into a checkpoint through `throughCursor`. The caller has
 * verified and committed the effect at that cursor, so the verifier is one import behind the log.
 * Returns the bytes written, or `null` when the fold did not run or outgrew the wire ceiling.
 */
async function tailFold(
  ctx: MutationCtx,
  field: CrdtField,
  effect: { payload: ArrayBuffer },
  verifier: Verifier,
  base: VerifiedBase,
  budget: FoldBudget,
  throughCursor: string,
): Promise<number | null> {
  if (!foldDue(base)) return null;
  verifier.import(effect.payload);
  const snapshot = verifier.snapshot(Math.min(budget.bytes, WIRE_CHECKPOINT_MAX_BYTES));
  if (!snapshot || snapshot.byteLength < 1) return null;
  const bytes = snapshot.byteLength;
  budget.bytes -= bytes;
  const chunks = Math.ceil(bytes / WIRE_BLOB_CHUNK_BYTES);
  const hash = await bytesHash(snapshot.buffer as ArrayBuffer);
  const now = readTime();
  const prior = await ctx.db
    .query("blobs")
    .withIndex("by_hash", (q) => q.eq("hash", hash))
    .unique();
  let blobId = prior?._id;
  if (prior) {
    if (prior.bytes !== bytes || prior.chunks !== chunks) return null;
  } else {
    blobId = await ctx.db.insert("blobs", {
      hash,
      bytes,
      chunks,
      state: "ready",
      createdAt: now,
      updatedAt: now,
    });
    for (let ordinal = 0; ordinal < chunks; ordinal += 1) {
      const start = ordinal * WIRE_BLOB_CHUNK_BYTES;
      const chunk = new Uint8Array(
        snapshot.subarray(start, Math.min(start + WIRE_BLOB_CHUNK_BYTES, bytes)),
      ).buffer;
      await ctx.db.insert("blobChunks", {
        blobId,
        ordinal,
        bytes: chunk,
        hash: await bytesHash(chunk),
      });
    }
  }
  if (!blobId) return null;
  const checkpointId = await ctx.db.insert("crdtCheckpoints", {
    fieldId: field._id,
    epoch: field.epoch,
    throughCursor,
    state: "ready",
    blobId,
    createdAt: now,
    updatedAt: now,
  });
  const superseded =
    base.checkpointId === undefined ? null : await ctx.db.get("crdtCheckpoints", base.checkpointId);
  const supersededBlob = superseded?.blobId ? await ctx.db.get("blobs", superseded.blobId) : null;
  if (
    superseded &&
    !(await checkpointRemove(ctx, superseded, removeRows(supersededBlob?.chunks ?? 0)))?.isDone
  ) {
    await ctx.db.patch("crdtCheckpoints", checkpointId, { sourceCheckpointId: superseded._id });
  }
  return bytes;
}

/**
 * One checkpoint blob, reassembled from its chunk rows. A chunk is a fixed-width slice of a single
 * Loro update, not an update of its own, so importing chunks individually fails the whole-blob
 * checksum the moment a checkpoint outgrows `WIRE_BLOB_CHUNK_BYTES`.
 */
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
  verifier: Verifier,
  effectBudget = MAX_VERIFY_EFFECTS,
  byteBudget = MAX_VERIFY_BYTES,
): Promise<{ value: unknown; bytes: number; effects: number }> {
  const sources: ArrayBuffer[] = [];
  const checkpoint = await readyCheckpointRead(ctx, field);
  if (checkpoint?.blobId) {
    const chunkBudget = Math.min(
      MAX_VERIFY_CHECKPOINT_CHUNKS,
      Math.ceil(byteBudget / WIRE_BLOB_CHUNK_BYTES),
    );
    const chunks = await ctx.db
      .query("blobChunks")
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
  const page = await effectTailRead(ctx, field, checkpoint?.throughCursor, effectBudget + 1);
  if (page.length > effectBudget)
    throw new Error(
      effectBudget === MAX_VERIFY_EFFECTS
        ? "CRDT materialization exceeds its effect bound for one field."
        : "CRDT materialization exhausted its row effect budget across the requested fields; materialize fewer fields per read.",
    );
  // Only committed effects of this field's current epoch contribute; a staged effect carries no
  // fieldId, so it is outside this range, and the state check keeps that an invariant, not luck.
  const tail = page.filter(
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
  verifier.reset();
  for (const source of sources) verifier.import(source);
  return { value: verifier.materialize(field.kind), bytes, effects: page.length };
}

interface VerifierExports {
  memory: WebAssembly.Memory;
  input_alloc(len: number): number;
  input_free(pointer: number, len: number): void;
  verify_reset(): void;
  verify_base_import(pointer: number, len: number): number;
  intent_verify?(
    intentPointer: number,
    intentLen: number,
    candidatePointer: number,
    candidateLen: number,
  ): number;
  materialize_json?(pointer: number, len: number): number;
  snapshot_export?(maxLen: number): number;
  output_pointer(): number;
  output_len(): number;
  error_pointer(): number;
  error_len(): number;
}

class Verifier {
  readonly #exports: VerifierExports;

  constructor(instance: WebAssembly.Instance) {
    this.#exports = instance.exports as unknown as VerifierExports;
  }

  reset(): void {
    this.#exports.verify_reset();
  }

  import(bytes: ArrayBuffer): void {
    const pointer = this.write(bytes);
    try {
      if (this.#exports.verify_base_import(pointer, bytes.byteLength) !== 0) this.fail();
    } finally {
      this.#exports.input_free(pointer, bytes.byteLength);
    }
  }

  verify(intent: ArrayBuffer, candidate: ArrayBuffer): boolean {
    const intentPointer = this.write(intent);
    const candidatePointer = this.write(candidate);
    try {
      const verify = this.#exports.intent_verify;
      if (!verify) throw new Error("CRDT Wasm does not support intent verification.");
      return verify(intentPointer, intent.byteLength, candidatePointer, candidate.byteLength) === 1;
    } finally {
      this.#exports.input_free(intentPointer, intent.byteLength);
      this.#exports.input_free(candidatePointer, candidate.byteLength);
    }
  }

  /** The verifier's own base, re-encoded as one checkpoint. `null` means it did not fit `max`. */
  snapshot(max: number): Uint8Array | null {
    const snapshot = this.#exports.snapshot_export;
    if (!snapshot) throw new Error("CRDT Wasm does not support checkpoint export.");
    if (snapshot(max) !== 0) return null;
    return new Uint8Array(
      this.#exports.memory.buffer,
      this.#exports.output_pointer(),
      this.#exports.output_len(),
    ).slice();
  }

  materialize(kind: "text" | "count" | "loro" | "set"): unknown {
    const bytes = new TextEncoder().encode(kind);
    const pointer = this.write(bytes.buffer);
    try {
      const materialize = this.#exports.materialize_json;
      if (!materialize) throw new Error("CRDT Wasm does not support materialization.");
      if (materialize(pointer, bytes.byteLength) !== 0) this.fail();
      return JSON.parse(
        new TextDecoder().decode(
          new Uint8Array(
            this.#exports.memory.buffer,
            this.#exports.output_pointer(),
            this.#exports.output_len(),
          ),
        ),
      );
    } finally {
      this.#exports.input_free(pointer, bytes.byteLength);
    }
  }

  private write(bytes: ArrayBuffer): number {
    const pointer = this.#exports.input_alloc(bytes.byteLength);
    if (pointer === 0) this.fail();
    new Uint8Array(this.#exports.memory.buffer, pointer, bytes.byteLength).set(
      new Uint8Array(bytes),
    );
    return pointer;
  }

  private fail(): never {
    const message = new TextDecoder().decode(
      new Uint8Array(
        this.#exports.memory.buffer,
        this.#exports.error_pointer(),
        this.#exports.error_len(),
      ),
    );
    throw new Error(`CRDT verifier failed: ${message}`);
  }
}

// Each artifact is one Cargo feature of the compactor crate, so its exports are disjoint:
// verify.wasm verifies loro `apply` intents only, scalar.wasm verifies every scalar-kind intent
// and every `initialize` intent of any kind, and loro.wasm only materializes.
type CrdtArtifact = "verify" | "scalar" | "loro";

function crdtArtifact(
  kind: "text" | "count" | "set" | "loro",
  purpose: "verify" | "materialize",
  initialize = false,
): CrdtArtifact {
  if (purpose === "verify") return kind === "loro" && !initialize ? "verify" : "scalar";
  return kind === "loro" ? "loro" : "scalar";
}

// The cache key is the artifact itself, so a reused instance is always the one selection asked for.
function verifierCache(): (artifact: CrdtArtifact) => Verifier {
  const instances = new Map<CrdtArtifact, Verifier>();
  return (artifact) => {
    const existing = instances.get(artifact);
    if (existing) return existing;
    const created = verifierFor(artifact);
    instances.set(artifact, created);
    return created;
  };
}

// Static, because the Convex UDF runtime refuses dynamic import while a query or mutation runs
// (isolate UdfPhase); verification runs inside commit and materialize.
function verifierFor(artifact: CrdtArtifact): Verifier {
  if (artifact === "verify") return new Verifier(instantiateVerify());
  if (artifact === "loro") return new Verifier(instantiateLoro());
  return new Verifier(instantiateScalar());
}

async function clientRead(ctx: MutationCtx, clientId: string) {
  return await ctx.db
    .query("clients")
    .withIndex("by_clientid", (q) => q.eq("clientId", clientId))
    .unique();
}

/**
 * A client owns a bounded set of CRDT peers rather than one.
 *
 * @remarks
 * The device store authors every scalar effect itself under one stable peer. A structural Loro
 * effect is authored by an application-owned `LoroDoc`, which is an independent Loro session with
 * its own peer, so one client legitimately presents one peer per live structural document; making
 * those documents share the device peer would let two of them mint conflicting operations under
 * the same `(peer, counter)` and diverge replicas permanently. Admission stays bounded and every
 * effect must name a peer already inside the set or one the set still has room for, so a client
 * cannot mint operations under an arbitrary peer.
 *
 * Oldest-first eviction is safe: an evicted peer is re-admitted by its next effect, and the only
 * thing it loses meanwhile is {@link tailIsSelfAuthored}'s witness exemption, which costs a rebase
 * rather than correctness.
 */
const MAX_CLIENT_PEERS = 64;

/** Admit `peerId` into this client's registered set and return the set that admission produced. */
async function peerAssert(
  ctx: MutationCtx,
  clientId: string,
  peerId: string,
): Promise<Set<string>> {
  const client = await clientRead(ctx, clientId);
  if (!client) throw new Error("CRDT client was not registered.");
  if (client.peerId === undefined) {
    await ctx.db.patch("clients", client._id, { peerId });
    return new Set([peerId]);
  }
  if (client.peerId === peerId || (client.peerIds ?? []).includes(peerId)) {
    return clientPeers(client);
  }
  const peerIds = [...(client.peerIds ?? []), peerId].slice(-MAX_CLIENT_PEERS);
  await ctx.db.patch("clients", client._id, { peerIds });
  return clientPeers({ ...client, peerIds });
}

/** Every peer this client owns: the device store's own peer plus its live document peers. */
function clientPeers(client: { peerId?: string; peerIds?: string[] } | null): Set<string> {
  const peers = new Set<string>(client?.peerIds ?? []);
  if (client?.peerId !== undefined) peers.add(client.peerId);
  return peers;
}

async function clientWrite(
  ctx: MutationCtx,
  clientId: string,
  runtime: { schemaHash: string; moduleGraphHash: string; contractId: string },
  identity?: string,
) {
  assertRuntime(runtime);
  const row = await clientRead(ctx, clientId);
  if (row?.retired) {
    throw new ConvexError({
      code: EMBEDDED_CLIENT_RETIRED,
      message: "Embedded remote client has been permanently retired.",
    });
  }
  const now = readTime();
  const fields = {
    schemaHash: runtime.schemaHash,
    moduleGraphHash: runtime.moduleGraphHash,
    contractId: CURRENT_WIRE_CONTRACT_ID,
    lastSeenAt: now,
    lastPushAt: now,
    ...(identity === undefined ? {} : { identity }),
  };
  if (row) {
    const { _id, _creationTime, identity: _oldIdentity, ...stored } = row;
    await ctx.db.replace("clients", _id, { ...stored, ...fields });
    return;
  } else {
    const id = await ctx.db.insert("clients", {
      clientId,
      ...fields,
      retired: false,
    });
    const created = await ctx.db.get("clients", id);
    if (!created) throw new Error("Created remote client was not readable.");
    return;
  }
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
