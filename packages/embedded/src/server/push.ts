import { ConvexError, v, type Infer } from "convex/values";
import { hostedError } from "../lib/error";
import {
  makeFunctionReference,
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/ledger";
import { commitRequestValidator, settlementValidator, snapshotValidator } from "../component/model";
import { currentRuntime } from "../contract/wire";
import { bytesHash, hashDocument } from "../lib/hash";
import type { AdmissionCode } from "../merge/refusal";
import type { EmbeddedSchemaPlacements } from "../schema/define";
import type { Embedded } from "./define";
import { wireChange } from "./capture";
import { assertReplicated } from "./query";
import {
  REPLAY_FIELD,
  assertWireAfterImages,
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
  type ReplayFailureCode,
  type ReplayRequest,
  type RevisionCandidate,
  type Settlement,
} from "./replay";
import { MAX_TRACKED_ROWS } from "./witness";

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
);

type Change = Awaited<ReturnType<typeof wireChange>>;
type Snapshot = Infer<typeof snapshotValidator>;
type RetainedCandidate = Extract<
  Infer<typeof commitRequestValidator>,
  { kind: "failure" }
>["revisions"][number];

/** The hosted endpoint a client pushes through: replayed mutations and reclamation progress. */
export class Push {
  readonly mutation: RegisteredMutation<
    "public",
    { request: Infer<typeof pushRequestValidator> },
    Promise<Settlement | null>
  >;

  constructor(private readonly installation: Embedded) {
    this.mutation = mutationGeneric({
      args: { request: pushRequestValidator },
      returns: v.union(settlementValidator, v.null()),
      handler: async (ctx, { request }) => await this.settle(ctx, request),
    });
  }

  private async settle(
    ctx: GenericMutationCtx<GenericDataModel>,
    args: Infer<typeof pushRequestValidator>,
  ): Promise<Settlement | null> {
    const { component, manifest, placements } = this.installation;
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
    if (ReplicaId.decode(args.replicaId) === undefined) throw replicaIdRefused();
    const identity = await identityAttribute(ctx);
    const { kind: _kind, functionName, args: authoredArgs, ...replay } = args;
    const { requestId } = await ctx.meta.getRequestMetadata();
    const { fingerprint, logicalFingerprint, tokenHash } = await replayHashes(
      requestId,
      functionName,
      authoredArgs,
      replay,
    );
    const target = makeFunctionReference<"mutation", Record<string, unknown>, unknown>(
      functionName,
    );
    // The replicated mutation replays the request itself and returns the wire settlement;
    // this call only survives its failure, which rolls the replay back and settles here.
    try {
      assertReplicated(manifest, functionName, "mutation");
      assertWireAfterImages(replay.afterImages, placements);
      if (Object.hasOwn(authoredArgs, REPLAY_FIELD)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Embedded mutation argument ${REPLAY_FIELD} is reserved.`,
        );
      }
      const settlement = replayedSettlement(
        await ctx.runMutation(target, { ...authoredArgs, [REPLAY_FIELD]: replay }),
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
      const failure = replayFailureOf(error, true) ?? {
        code: "EMBEDDED_REJECTED" as const,
        targets: [],
        reason: error instanceof Error ? error.message : String(error),
      };
      const outcome =
        failure.code === "EMBEDDED_CONFLICT"
          ? "conflict"
          : failure.code === "EMBEDDED_REBASE"
            ? "rebase"
            : "rejected";
      const targets = outcome === "rejected" ? [] : uniqueTargets(failure.targets);
      if (outcome === "conflict") {
        console.warn(
          `embedded push ${replay.mutationId} (${functionName}) conflicted: ${failure.reason ?? "no witness detail"}`,
        );
      }
      const changes = await this.changes(ctx, targets);
      // Only rows the deployment's own run of the handler wrote are kept: a refusal the handler
      // raised names none, so a write the application denied leaves nothing on the deployment.
      const written = uniqueTargets(failure.targets);
      const revisions =
        outcome === "rebase" || written.length === 0 || !offered(replay.afterImages, placements)
          ? []
          : await retainedCandidates(
              written,
              args.afterImages,
              replay.merge,
              failure.code === "EMBEDDED_CONFLICT" ? await this.changes(ctx, written) : undefined,
              this.installation.mergeFields,
            );
      const settlement = failureSettlement(
        replay.mutationId,
        failure.code,
        failure.reason,
        failure.refusal,
      );
      try {
        return await ctx.runMutation(component.protocol.commit, {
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
            revisions,
            mutationTime: replay.mutationTime,
          },
        });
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
    if (targets.length > MAX_TRACKED_ROWS) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded failure settlement accepts at most ${MAX_TRACKED_ROWS} targets.`,
      );
    }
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
  code: ReplayFailureCode,
  reason?: string,
  refusal?: AdmissionCode,
): FailureSettlementInput {
  const base = { mutationId, inserts: [], schedules: [], uploads: [], revisions: [] };
  if (code === "EMBEDDED_REBASE") return { ...base, outcome: "rebase", error: { code } };
  const bounded = boundedRejectionReason(reason);
  const detail = bounded === undefined ? {} : { reason: bounded };
  if (code === "EMBEDDED_CONFLICT")
    return { ...base, outcome: "conflict", error: { code, ...detail } };
  if (code === "EMBEDDED_INADMISSIBLE") {
    // A refusal the component did not name is no admission verdict it can stand behind.
    return refusal === undefined
      ? { ...base, outcome: "rejected", error: { code: "EMBEDDED_REJECTED", ...detail } }
      : { ...base, outcome: "rejected", error: { code, refusal } };
  }
  return { ...base, outcome: "rejected", error: { code, ...detail } };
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

/** Whether a replay's after-images address only what it may write: nothing else is kept. */
function offered(afterImages: RevisionCandidate[], placements: EmbeddedSchemaPlacements): boolean {
  try {
    assertWireAfterImages(afterImages, placements);
    return true;
  } catch {
    return false;
  }
}

/**
 * The versions a refused replay keeps, one per row the deployment's run of it wrote or whose field
 * it edited: the row's after-image, beside the bytes of every group it authored there. A conflict keeps an after-image
 * only where it differs from the row the deployment holds, since the rest was not lost; any other
 * refusal keeps every one. A row whose fields alone were edited carries no value.
 */
async function retainedCandidates(
  written: Array<{ table: string; rowId: string }>,
  offeredImages: RevisionCandidate[],
  offeredEffects: ReplayRequest["merge"],
  current: Change[] | undefined,
  mergeFields: Embedded["mergeFields"],
): Promise<RetainedCandidate[]> {
  const key = (table: string, rowId: string) => `${table}\u0000${rowId}`;
  const wrote = new Set(written.map(({ table, rowId }) => key(table, rowId)));
  const afterImages = offeredImages.filter((image) => wrote.has(key(image.table, image.rowId)));
  const effects = offeredEffects.filter((effect) => wrote.has(key(effect.table, effect.rowId)));
  const held = new Map(current?.map((change) => [key(change.table, change.rowId), change]));
  const snapshots = new Map<string, Snapshot[]>();
  for (const effect of effects) {
    const bytes = effect.payload;
    const row = key(effect.table, effect.rowId);
    snapshots.set(row, [
      ...(snapshots.get(row) ?? []),
      { field: effect.field, kind: effect.kind, bytes, hash: await bytesHash(bytes) },
    ]);
  }
  const retained: RetainedCandidate[] = [];
  const kept = new Set<string>();
  for (const candidate of afterImages) {
    const row = key(candidate.table, candidate.rowId);
    const groups = snapshots.get(row) ?? [];
    kept.add(row);
    if (current !== undefined && groups.length === 0) {
      const change = held.get(row);
      const same =
        candidate.content === "deleted"
          ? change?.op === "del"
          : change?.op === "put" &&
            (await hashDocument(candidate.value, mergeFields.get(candidate.table)?.keys())) ===
              change.plainHash;
      if (same) continue;
    }
    retained.push(
      candidate.content === "deleted"
        ? { content: "deleted", table: candidate.table, rowId: candidate.rowId }
        : {
            content: "value",
            table: candidate.table,
            rowId: candidate.rowId,
            value: candidate.value,
            snapshots: groups,
          },
    );
  }
  for (const effect of effects) {
    const row = key(effect.table, effect.rowId);
    if (kept.has(row)) continue;
    kept.add(row);
    retained.push({
      content: "fields",
      table: effect.table,
      rowId: effect.rowId,
      snapshots: snapshots.get(row) ?? [],
    });
  }
  return retained;
}
