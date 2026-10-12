import { Meter } from "../component/meter";
import { ConvexError, v, type Infer } from "convex/values";
import { hostedError, redacted } from "../lib/error";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import {
  makeFunctionReference,
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/ledger";
import { settlementValidator } from "../component/model";
import { currentRuntime } from "../contract/wire";
import type { Installation } from "./installation";
import { wireChange } from "./capture";
import { assertReplicated } from "./query";
import {
  REPLAY_FIELD,
  boundedRejectionReason,
  convexErrorData,
  replayFailureOf,
  identityAttribute,
  replayHashes,
  replayRequestValidator,
  replayedSettlement,
  runtimeRequestValidator,
  withCarriedEffectRows,
  type FailureSettlementInput,
  type ReplayFailure,
  type Settlement,
} from "./replay";

const pushRequestValidator = v.union(
  v.object({
    kind: v.literal("mutation"),
    functionName: v.string(),
    args: v.any(),
    ...replayRequestValidator.fields,
  }),
  v.object({
    kind: v.literal("progress"),
    replicaId: v.string(),
    consumedSeq: v.int64(),
    runtime: runtimeRequestValidator,
  }),
  v.object({
    kind: v.literal("upload"),
    replicaId: v.string(),
    localStorageId: v.string(),
    sha256: v.string(),
    size: v.number(),
    runtime: runtimeRequestValidator,
  }),
  v.object({
    kind: v.literal("uploaded"),
    replicaId: v.string(),
    localStorageId: v.string(),
    storageId: v.string(),
    runtime: runtimeRequestValidator,
  }),
);

const uploadAnswerValidator = v.union(
  v.object({ uploadUrl: v.string() }),
  v.object({ storageId: v.string() }),
);

type UploadAnswer = Infer<typeof uploadAnswerValidator>;

type Change = Awaited<ReturnType<typeof wireChange>>;

/**
 * The hosted endpoint a client pushes through: replayed mutations, reclamation progress, and the
 * reservation and binding of each file a replica uploads.
 */
export class Push {
  readonly mutation: RegisteredMutation<
    "public",
    { request: Infer<typeof pushRequestValidator> },
    Promise<Settlement | UploadAnswer | null>
  >;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pushRequestValidator },
      returns: v.union(settlementValidator, uploadAnswerValidator, v.null()),
      handler: async (ctx, { request }) =>
        request.kind === "upload" || request.kind === "uploaded"
          ? await this.upload(ctx, request)
          : await this.settle(ctx, request),
    });
  }

  /**
   * A replica's upload of a file it stored. `upload` reserves it under the caller's identity and
   * replica by its local id, digest and size, and answers an upload URL, or the file an earlier
   * attempt bound. `uploaded` binds the file that URL stored once the digest and size Convex
   * recorded for it are the ones reserved. Every file the deployment admits through this endpoint
   * is bound to the replica that reserved it, so it is the deployment's copy of that device's
   * file, and the replay of the device's own delete removes it.
   */
  private async upload(
    ctx: GenericMutationCtx<GenericDataModel>,
    request: Extract<Infer<typeof pushRequestValidator>, { kind: "upload" | "uploaded" }>,
  ): Promise<UploadAnswer> {
    const { component } = this.installation;
    if (ReplicaId.decode(request.replicaId) === undefined) throw replicaIdRefused();
    currentRuntime(request.runtime);
    if (request.localStorageId.length === 0) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An upload's localStorageId is empty.");
    }
    const identity = await identityAttribute(ctx);
    const key = {
      ...(identity === null ? {} : { identity }),
      replicaId: request.replicaId,
      localStorageId: request.localStorageId,
    };
    if (request.kind === "upload") {
      if (!/^[0-9a-f]{64}$/.test(request.sha256)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An upload's sha256 must be a lowercase 64-character hex digest.",
        );
      }
      if (!Number.isSafeInteger(request.size) || request.size < 0) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An upload's size must be a nonnegative safe integer.",
        );
      }
      const bound = await ctx.runMutation(component.protocol.reserve, {
        request: { ...key, sha256: request.sha256, size: request.size },
      });
      return bound === null
        ? { uploadUrl: await ctx.storage.generateUploadUrl() }
        : { storageId: bound };
    }
    const storageId = ctx.db.system.normalizeId("_storage", request.storageId);
    const stored = storageId === null ? null : await ctx.db.system.get("_storage", storageId);
    if (stored === null) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `File ${request.storageId} not found.`);
    }
    return {
      storageId: await ctx.runMutation(component.protocol.bind, {
        request: {
          ...key,
          storageId: stored._id,
          // A `_storage` document carries its digest base64; a reservation keeps it hex.
          sha256: Hex.encode(unbase64(stored.sha256)),
          size: stored.size,
          creationTime: stored._creationTime,
        },
      }),
    };
  }

  private async settle(
    ctx: GenericMutationCtx<GenericDataModel>,
    args: Exclude<Infer<typeof pushRequestValidator>, { kind: "upload" | "uploaded" }>,
  ): Promise<Settlement | null> {
    const { component, manifest } = this.installation;
    if (args.kind === "progress") {
      if (ReplicaId.decode(args.replicaId) === undefined) throw replicaIdRefused();
      currentRuntime(args.runtime);
      const identity = await identityAttribute(ctx);
      await ctx.runMutation(component.protocol.progress, {
        replicaId: args.replicaId,
        consumedSeq: args.consumedSeq,
        ...(identity === null ? {} : { identity }),
      });
      return null;
    }
    const runtime = currentRuntime(args.runtime);
    if (
      ReplicaId.decode(args.replicaId) === undefined ||
      ReplicaId.decode(args.replicaRoot) === undefined
    )
      throw replicaIdRefused();
    const { kind: _kind, functionName, args: authoredArgs, ...replay } = args;
    const target = makeFunctionReference<"mutation", Record<string, unknown>, unknown>(
      functionName,
    );
    // The replicated mutation replays the request itself and returns the wire settlement;
    // this call only survives its failure, which rolls the replay back and settles here.
    const meter = new Meter(ctx);
    try {
      assertReplicated(manifest, functionName, "mutation");
      if (Object.hasOwn(authoredArgs, REPLAY_FIELD)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Embedded mutation argument ${REPLAY_FIELD} is reserved.`,
        );
      }
      // The replay runs under what the transaction has left less what settling it refused
      // spends, so a replay past a Convex limit settles typed here rather than failing the push.
      const settlement = replayedSettlement(
        await ctx.runMutation(
          target,
          { ...authoredArgs, [REPLAY_FIELD]: { ...replay, settle: true } },
          { transactionLimits: await meter.residual(Meter.SETTLE) },
        ),
      );
      if (settlement === undefined) {
        throw new ConvexError({
          code: "EMBEDDED_INELIGIBLE_FUNCTION",
          message: "Only mutations created by defineEmbedded can be replayed.",
        });
      }
      return settlement;
    } catch (error) {
      const duplicate = duplicateSettlement(error);
      if (duplicate !== null) {
        return withCarriedEffectRows(replay.merge, await this.refreshed(ctx, duplicate));
      }
      // A replay past a Convex limit outside its handler (its commit, its rows' copies) fails
      // its nested transaction untyped; it settles refused as one its handler hit does.
      const refusal = (await meter.refuse(error))?.data.message;
      const [identity, { requestId }] = await Promise.all([
        identityAttribute(ctx),
        ctx.meta.getRequestMetadata(),
      ]);
      const disclosed = refusal === undefined ? redacted(error, requestId) : undefined;
      const failure: ReplayFailure = replayFailureOf(error, true) ?? {
        code: "EMBEDDED_REJECTED",
        targets: [],
        ...(disclosed === undefined ? {} : { reason: disclosed.message }),
        ...(disclosed !== undefined && "data" in disclosed ? { data: disclosed.data } : {}),
      };
      // A refused write is kept on its device alone: keeping it here would store what the
      // deployment denied. A rebase retries once the device holds what the deployment does.
      const changes = await this.changes(
        ctx,
        failure.code === "EMBEDDED_REBASE" ? uniqueTargets(failure.targets) : [],
      );
      const { fingerprint, logicalFingerprint, tokenHash } = replayHashes(
        requestId,
        functionName,
        authoredArgs,
        replay,
      );
      const settlement =
        refusal === undefined
          ? failureSettlement(replay.mutationId, failure)
          : failureSettlement(replay.mutationId, {
              code: "EMBEDDED_INADMISSIBLE",
              targets: [],
              reason: refusal,
              refusal: "limitExceeded",
            });
      try {
        const { settlement: committed } = await ctx.runMutation(component.replay.commit, {
          request: {
            kind: "failure",
            replicaId: args.replicaId,
            commitSeq: args.commitSeq,
            consumedSeq: args.consumedSeq,
            replayId: args.replayId,
            fingerprint,
            logicalFingerprint,
            tokenHash,
            runtime,
            ...(identity === null ? {} : { identity }),
            settlement,
            changes,
          },
        });
        return committed;
      } catch (error) {
        // A retried failure was already settled; the ledger answers with what it recorded.
        const settled = duplicateSettlement(error);
        if (settled === null) throw error;
        return withCarriedEffectRows(replay.merge, await this.refreshed(ctx, settled));
      }
    }
  }

  private async changes(
    ctx: GenericMutationCtx<GenericDataModel>,
    targets: Array<{ table: string; rowId: string }>,
  ): Promise<Change[]> {
    const { tableNames } = this.installation;
    const allowed = new Set(tableNames);
    const changes: Change[] = [];
    for (const { table, rowId } of targets) {
      if (!allowed.has(table))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Unknown Embedded table ${table}.`);
      const known = ctx.db.normalizeId(table, rowId);
      if (known === null)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Invalid Embedded row ID for ${table}.`);
      changes.push(
        await wireChange(this.installation, table, rowId, await ctx.db.get(table, known)),
      );
    }
    return changes;
  }

  private async refreshed(
    ctx: GenericMutationCtx<GenericDataModel>,
    settlement: Settlement,
  ): Promise<Settlement> {
    if (settlement.outcome !== "applied") {
      return settlement;
    }
    const originalTargets = new Set(
      settlement.authoritative.map(({ table, rowId }) => `${table}\u0000${rowId}`),
    );
    const targets = uniqueTargets(
      [...settlement.authoritative, ...settlement.merge].map(({ table, rowId }) => ({
        table,
        rowId,
      })),
    );
    if (targets.length === 0) return settlement;
    const current = await this.changes(ctx, targets);
    return {
      ...settlement,
      authoritative: current.filter(
        (change) =>
          change.op === "del" || originalTargets.has(`${change.table}\u0000${change.rowId}`),
      ),
    };
  }
}

function replicaIdRefused(): ConvexError<{ code: string; message: string }> {
  return new ConvexError({
    code: "EMBEDDED_INVALID_REPLICA_ID",
    message: "Replica ID must be a nonzero lowercase 32-hex value.",
  });
}

function failureSettlement(
  mutationId: string,
  { code, reason, refusal, ...failure }: ReplayFailure,
): FailureSettlementInput {
  const base = { mutationId, inserts: [], schedules: [], uploads: [], revisions: [] };
  if (code === "EMBEDDED_REBASE") return { ...base, outcome: "rebase", error: { code } };
  const bounded = boundedRejectionReason(reason);
  const detail = bounded === undefined ? {} : { reason: bounded };
  // The handler's `ConvexError` data reaches the device as Convex sends a client `errorData`.
  const data = "data" in failure ? { data: failure.data } : {};
  if (code === "EMBEDDED_INADMISSIBLE") {
    // A refusal the component did not name is no admission verdict it can stand behind.
    return refusal === undefined
      ? { ...base, outcome: "rejected", error: { code: "EMBEDDED_REJECTED", ...detail, ...data } }
      : { ...base, outcome: "rejected", error: { code, refusal, ...detail } };
  }
  return { ...base, outcome: "rejected", error: { code, ...detail, ...data } };
}

function uniqueTargets(
  targets: Array<{ table: string; rowId: string }>,
): Array<{ table: string; rowId: string }> {
  const unique = new Map<string, { table: string; rowId: string }>();
  for (const target of targets) unique.set(`${target.table}\u0000${target.rowId}`, target);
  return Array.from(unique.values());
}

/** The settlement a duplicate commit carried, when `error` is one. */
function duplicateSettlement(error: unknown): Settlement | null {
  const data =
    convexErrorData(error) ?? (error instanceof Error ? convexErrorData(error.cause) : null);
  if (data === null || data.code !== "EMBEDDED_DUPLICATE") return null;
  return replayedSettlement(data.settlement) ?? null;
}
