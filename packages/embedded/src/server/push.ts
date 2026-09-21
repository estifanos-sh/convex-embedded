import { ConvexError, v, type Infer } from "convex/values";
import {
  makeFunctionReference,
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { authoritativeChange, settlementValidator } from "../component/model";
import { ReplicaId } from "../component/replica";
import { currentRuntime } from "../contract/wire";
import { hashDocument, hashValue } from "../lib/hash";
import { projectWireDoc } from "../schema/define";
import type { Installation } from "./installation";
import { assertReplicatedTarget } from "./query";
import {
  REPLAY_FIELD,
  assertWireAfterImages,
  boundedRejectionReason,
  convexErrorData,
  embeddedFailure,
  identityAttribute,
  replayHashes,
  replayRequestValidator,
  replayedSettlement,
  runtimeRequestValidator,
  withCarriedEffectRows,
  type FailureSettlementInput,
  type ReplayFailureCode,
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

type Change =
  | { op: "put"; table: string; rowId: string; fields: unknown; contentHash: string }
  | { op: "del"; table: string; rowId: string; contentHash: string };

/** The hosted endpoint a client pushes through: replayed mutations and reclamation progress. */
export class Push {
  readonly mutation: RegisteredMutation<
    "public",
    { request: Infer<typeof pushRequestValidator> },
    Promise<Settlement | null>
  >;

  constructor(private readonly installation: Installation) {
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
    if (args.kind === "mutation") {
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
        assertReplicatedTarget(manifest, functionName, "mutation");
        assertWireAfterImages(replay.afterImages, placements);
        if (Object.hasOwn(authoredArgs, REPLAY_FIELD)) {
          throw new Error(`Embedded mutation argument ${REPLAY_FIELD} is reserved.`);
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
        const failure = embeddedFailure(error) ?? {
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
        const targetKeys = new Set(targets.map(({ table, rowId }) => `${table}\u0000${rowId}`));
        const revisions: RevisionCandidate[] =
          outcome === "rebase"
            ? []
            : await divergentRevisionCandidates(
                args.afterImages.filter((candidate) =>
                  targetKeys.has(`${candidate.table}\u0000${candidate.rowId}`),
                ),
                changes,
                this.installation.mergeFields,
              );
        const settlement = failureSettlement(replay.mutationId, failure.code, failure.reason);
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
          },
        });
      }
    }
    throw new Error("Unknown Embedded protocol push.");
  }

  private async changes(
    ctx: GenericMutationCtx<GenericDataModel>,
    targets: Array<{ table: string; rowId: string }>,
  ): Promise<Change[]> {
    const { tableNames, mergeFields, placements } = this.installation;
    if (targets.length > MAX_TRACKED_ROWS) {
      throw new Error(`Embedded failure settlement accepts at most ${MAX_TRACKED_ROWS} targets.`);
    }
    const allowed = new Set(tableNames);
    const changes: Change[] = [];
    for (const { table, rowId } of targets) {
      if (!allowed.has(table)) throw new Error(`Unknown Embedded table ${table}.`);
      const known = ctx.db.normalizeId(table, rowId);
      if (known === null) throw new Error(`Invalid Embedded row ID for ${table}.`);
      const row = await ctx.db.get(table, known);
      if (row === null) {
        changes.push({ op: "del", table, rowId, contentHash: await hashValue(null) });
      } else {
        const wire = projectWireDoc(placements, table, row);
        changes.push({
          op: "put",
          table,
          rowId,
          fields: wire,
          contentHash: await hashDocument(wire, mergeFields.get(table)?.keys()),
        });
      }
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
      authoritative: current
        .filter(
          (change) =>
            change.op === "del" || originalTargets.has(`${change.table}\u0000${change.rowId}`),
        )
        .map(authoritativeChange),
    };
  }
}

function replicaIdRefused(): Error {
  return new Error("Replica ID must be a nonzero lowercase 32-hex value.");
}

function failureSettlement(
  mutationId: string,
  code: ReplayFailureCode,
  reason?: string,
): FailureSettlementInput {
  const base = {
    mutationId,
    inserts: [],
    schedules: [],
    uploads: [],
    revisions: [],
  };
  switch (code) {
    case "EMBEDDED_CONFLICT": {
      const bounded = boundedRejectionReason(reason);
      return {
        ...base,
        outcome: "conflict",
        error: { code, ...(bounded === undefined ? {} : { reason: bounded }) },
      };
    }
    case "EMBEDDED_REBASE":
      return { ...base, outcome: "rebase", error: { code } };
    case "EMBEDDED_DIVERGENCE":
    case "EMBEDDED_REJECTED": {
      const bounded = boundedRejectionReason(reason);
      return {
        ...base,
        outcome: "rejected",
        error: { code, ...(bounded === undefined ? {} : { reason: bounded }) },
      };
    }
  }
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

async function divergentRevisionCandidates(
  candidates: RevisionCandidate[],
  authoritative: Change[],
  mergeFields: Installation["mergeFields"],
): Promise<RevisionCandidate[]> {
  const current = new Map(
    authoritative.map((change) => [`${change.table}\u0000${change.rowId}`, change]),
  );
  const divergent: RevisionCandidate[] = [];
  for (const candidate of candidates) {
    const change = current.get(`${candidate.table}\u0000${candidate.rowId}`);
    if (candidate.content === "deleted") {
      if (change?.op !== "del") divergent.push(candidate);
      continue;
    }
    if (
      change?.op !== "put" ||
      (await hashDocument(candidate.value, mergeFields.get(candidate.table)?.keys())) !==
        change.contentHash
    ) {
      divergent.push(candidate);
    }
  }
  return divergent;
}
