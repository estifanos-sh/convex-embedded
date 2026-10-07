import { Budget } from "./budget";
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
import { settlementValidator } from "../component/model";
import { currentRuntime } from "../contract/wire";
import type { AdmissionCode } from "../merge/refusal";
import type { Installation } from "./installation";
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
);

type Change = Awaited<ReturnType<typeof wireChange>>;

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
      // The replay runs under what the transaction has left less what settling it refused
      // spends, so a replay past a Convex limit settles typed here rather than failing the push.
      const settlement = replayedSettlement(
        await ctx.runMutation(
          target,
          { ...authoredArgs, [REPLAY_FIELD]: replay },
          { transactionLimits: Budget.nested(await ctx.meta.getTransactionMetrics()) },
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
      const refusal = await Budget.refused(ctx.meta, error);
      const failure = replayFailureOf(error, true) ?? {
        code: "EMBEDDED_REJECTED" as const,
        targets: [],
        reason: error instanceof Error ? error.message : String(error),
      };
      // A refused write is kept on its device alone: keeping it here would store what the
      // deployment denied. A rebase retries once the device holds what the deployment does.
      const changes = await this.changes(
        ctx,
        failure.code === "EMBEDDED_REBASE" ? uniqueTargets(failure.targets) : [],
      );
      const settlement =
        refusal === undefined
          ? failureSettlement(replay.mutationId, failure.code, failure.reason, failure.refusal)
          : failureSettlement(replay.mutationId, "EMBEDDED_INADMISSIBLE", refusal, "limitExceeded");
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
  const base = { mutationId, inserts: [], schedules: [], uploads: [] };
  if (code === "EMBEDDED_REBASE") return { ...base, outcome: "rebase", error: { code } };
  const bounded = boundedRejectionReason(reason);
  const detail = bounded === undefined ? {} : { reason: bounded };
  if (code === "EMBEDDED_INADMISSIBLE") {
    // A refusal the component did not name is no admission verdict it can stand behind.
    return refusal === undefined
      ? { ...base, outcome: "rejected", error: { code: "EMBEDDED_REJECTED", ...detail } }
      : { ...base, outcome: "rejected", error: { code, refusal, ...detail } };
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
