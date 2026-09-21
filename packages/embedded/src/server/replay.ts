import { ConvexError, v, type Infer } from "convex/values";
import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import {
  failureSettlementInputValidator,
  insertRefValidator,
  mergeEffectValidator,
  revisionCheckpointValidator,
  settlementValidator,
} from "../component/model";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { canonicalJson, hashValue } from "../lib/hash";
import { record } from "../lib/record";
import { projectWireDoc, type EmbeddedSchemaPlacements } from "../schema/define";
import { readWitnessValidator } from "./witness";

/** The argument a replicated mutation's replay envelope travels under; reserved from applications. */
export const REPLAY_FIELD = "embeddedReplay";
const REJECTION_REASON_MAX = 512;

export type ReplayRequest = Infer<typeof replayRequestValidator>;
export type Settlement = Infer<typeof settlementValidator>;
export type FailureSettlementInput = Infer<typeof failureSettlementInputValidator>;
export type RevisionCandidate =
  | { content: "value"; table: string; rowId: string; value: unknown }
  | { content: "deleted"; table: string; rowId: string };
export type InsertRef = { mutationId: string; ordinal: number; table: string };
export type ReplayFailureCode =
  | "EMBEDDED_CONFLICT"
  | "EMBEDDED_REJECTED"
  | "EMBEDDED_REBASE"
  | "EMBEDDED_DIVERGENCE";
export type ReplayFailure = {
  code: ReplayFailureCode;
  targets: Array<{ table: string; rowId: string }>;
  reason?: string;
};

export const runtimeRequestValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
});

const replayValidator = v.object({
  replicaId: v.string(),
  commitSeq: v.int64(),
  consumedSeq: v.int64(),
  mutationId: v.string(),
  replayId: v.string(),
  logicalFingerprint: v.string(),
  runtime: v.object({
    schemaHash: v.string(),
    moduleGraphHash: v.string(),
    contractId: v.string(),
  }),
  resultHash: v.string(),
  mutationTime: v.number(),
  randomSeed: v.string(),
  inserts: v.array(insertRefValidator),
  reads: v.array(readWitnessValidator),
  schedules: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
  uploads: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
  merge: v.array(mergeEffectValidator),
  revisionCheckpoints: v.array(revisionCheckpointValidator),
});

const afterImagesValidator = v.array(
  v.union(
    v.object({
      content: v.literal("value"),
      table: v.string(),
      rowId: v.string(),
      value: v.any(),
    }),
    v.object({
      content: v.literal("deleted"),
      table: v.string(),
      rowId: v.string(),
    }),
  ),
);

/**
 * A client's replay of one local mutation, as the replicated mutation receives it under the
 * reserved argument: everything but the mutation's own name and arguments, which the call
 * itself carries.
 */
export const replayRequestValidator = v.object({
  ...replayValidator.fields,
  afterImages: afterImagesValidator,
});

export function withCarriedEffectRows(
  carried: Array<{ effectId: string; rowId: string }>,
  settlement: Settlement,
): Settlement {
  if (carried.length === 0 || settlement.merge.length === 0) return settlement;
  const rows = new Map(carried.map((effect) => [effect.effectId, effect.rowId]));
  return {
    ...settlement,
    merge: settlement.merge.map((effect) => ({
      ...effect,
      rowId: rows.get(effect.effectId) ?? effect.rowId,
    })),
  };
}

export function boundedRejectionReason(reason: string | undefined): string | undefined {
  if (reason === undefined || reason.length === 0) return undefined;
  return Array.from(reason).slice(0, REJECTION_REASON_MAX).join("");
}

export function assertWireAfterImages(
  candidates: RevisionCandidate[],
  placements: EmbeddedSchemaPlacements,
): void {
  const replicated = new Set(placements.replicatedTables);
  for (const candidate of candidates) {
    if (!replicated.has(candidate.table)) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image addresses non-replicated table ${candidate.table}.`,
      });
    }
    if (candidate.content !== "value") continue;
    const value = record(candidate.value);
    if (value === undefined) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image for ${candidate.table} is not a document.`,
      });
    }
    if (
      canonicalJson(projectWireDoc(placements, candidate.table, value)) !== canonicalJson(value)
    ) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image contains non-replicated fields for ${candidate.table}.`,
      });
    }
  }
}

export function effectReferencesMatch(
  expected: readonly { mutationId: string; ordinal: number }[] | undefined,
  mutationId: string,
  count: number,
): boolean {
  return (
    expected === undefined ||
    (expected.length === count &&
      expected.every(
        (reference, ordinal) =>
          reference.mutationId === mutationId && reference.ordinal === ordinal,
      ))
  );
}

export function assertExpectedInserts(
  mutationId: string,
  expected: InsertRef[],
  actual: Array<{ ordinal: number; table: string; id: string }>,
): void {
  if (
    expected.length !== actual.length ||
    expected.some(
      (insert, index) =>
        insert.mutationId !== mutationId ||
        insert.ordinal !== index ||
        insert.table !== actual[index]?.table,
    )
  ) {
    throw new ConvexError({
      code: "EMBEDDED_INSERT_REF",
      message: "Carried insert references do not match authoritative insert order.",
    });
  }
}

export async function identityAttribute(
  ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth">,
): Promise<string | null> {
  const identity = await ctx.auth.getUserIdentity();
  return identity ? await hashValue(identity.tokenIdentifier) : null;
}

export function replayFailure(
  code: ReplayFailureCode,
  changes: Array<{ table: string; rowId: string }>,
  reason?: string,
): ConvexError<{
  kind: string;
  code: string;
  message: string;
  targets: Array<{ table: string; rowId: string }>;
}> {
  return new ConvexError({
    kind: "embeddedReplayFailure",
    code,
    message: replayFailureMessage(code),
    targets: changes.map(({ table, rowId }) => ({ table, rowId })),
    ...(reason === undefined ? {} : { reason }),
  });
}

export function embeddedFailure(error: unknown): ReplayFailure | null {
  const data = convexErrorData(error);
  if (data?.kind !== "embeddedReplayFailure") return null;
  return replayFailureData(data);
}

export function componentFailure(error: unknown): ReplayFailure | null {
  const data = convexErrorData(error);
  return data === null ? null : replayFailureData(data);
}

export function convexErrorData(error: unknown): Record<string, unknown> | null {
  return error instanceof ConvexError ? (record(error.data) ?? null) : null;
}

function replayFailureData(data: Record<string, unknown>): ReplayFailure | null {
  const code = data.code;
  if (
    code !== "EMBEDDED_CONFLICT" &&
    code !== "EMBEDDED_REJECTED" &&
    code !== "EMBEDDED_REBASE" &&
    code !== "EMBEDDED_DIVERGENCE"
  ) {
    return null;
  }
  const targets = Array.isArray(data.targets)
    ? data.targets.flatMap((target) => {
        const { table, rowId } = record(target) ?? {};
        return typeof table === "string" && typeof rowId === "string" ? [{ table, rowId }] : [];
      })
    : [];
  return { code, targets, ...(typeof data.reason === "string" ? { reason: data.reason } : {}) };
}

/** A wire settlement, or `undefined` for anything else; both hosted paths return it bare. */
export function replayedSettlement(value: unknown): Settlement | undefined {
  const replayed = record(value);
  return typeof replayed?.mutationId === "string" && typeof replayed.outcome === "string"
    ? (replayed as Settlement)
    : undefined;
}

/**
 * The identities a replay carries into the component: the request's full fingerprint, its
 * logical one, and the token that ties it to this hosted request. A replicated mutation and the
 * push that forwards to it share the request, so both derive the same token.
 */
export async function replayHashes(
  requestId: string,
  functionName: string,
  args: Record<string, unknown>,
  replay: ReplayRequest,
): Promise<{ fingerprint: string; logicalFingerprint: string; tokenHash: string }> {
  const [fingerprint, logicalFingerprint, tokenHash] = await Promise.all([
    hashValue({
      functionName,
      args,
      resultHash: replay.resultHash,
      inserts: replay.inserts,
      reads: replay.reads,
      mutationTime: replay.mutationTime,
      randomSeed: replay.randomSeed,
      schedules: replay.schedules,
      uploads: replay.uploads,
      merge: replay.merge,
      revisionCheckpoints: replay.revisionCheckpoints,
      afterImages: replay.afterImages,
    }),
    hashValue({ functionName, args }),
    hashValue({ requestId, functionName }),
  ]);
  return { fingerprint, logicalFingerprint, tokenHash };
}

function replayFailureMessage(code: ReplayFailureCode): string {
  if (code === "EMBEDDED_CONFLICT") {
    return "An authoritative plain read changed after the local mutation ran.";
  }
  if (code === "EMBEDDED_REBASE") {
    return "An authoritative merge dependency advanced after the local mutation ran.";
  }
  if (code === "EMBEDDED_DIVERGENCE") {
    return "The authoritative mutation result diverged from the local mutation result.";
  }
  return "The authoritative mutation rejected the optimistic local write.";
}
