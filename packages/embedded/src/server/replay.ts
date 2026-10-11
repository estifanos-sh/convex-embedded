import { ConvexError, v, type Infer, type Value as ConvexValue } from "convex/values";
import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import {
  failureSettlementInputValidator,
  mergeEffectValidator,
  settlementValidator,
} from "../component/model";
import { ADMISSION_CODES, type AdmissionCode } from "../merge/refusal";
import { hashValue } from "../lib/hash";
import { record } from "../lib/record";
import { unbuffer } from "../merge/identity";
import { projectWireDoc, type EmbeddedSchemaPlacements } from "../schema/define";
import { readWitnessValidator } from "./witness";
import { revisionValidator } from "../contract/revision";
import { WIRE_REASON_CHARS } from "../contract/generated";
import { hostedError } from "../lib/error";
import { Value } from "../runtime/value";
import { Seeds, type Seed, type Seeded } from "./seeds";

/** The argument a replicated mutation's replay envelope travels under; reserved from applications. */
export const REPLAY_FIELD = "embeddedReplay";
const REJECTION_REASON_MAX = WIRE_REASON_CHARS;
const REPLAY_FAILURE_CODES = [
  "EMBEDDED_REBASE",
  "EMBEDDED_REJECTED",
  "EMBEDDED_INADMISSIBLE",
] as const;
const REPLAY_FAILURE_MESSAGES: Record<ReplayFailureCode, string> = {
  EMBEDDED_REBASE: "An authoritative merge dependency advanced after the local mutation ran.",
  EMBEDDED_REJECTED: "The authoritative mutation rejected the optimistic local write.",
  EMBEDDED_INADMISSIBLE:
    "The authoritative field refused a merge group the local mutation authored.",
};

export type ReplayRequest = Infer<typeof replayRequestValidator>;
export type Settlement = Infer<typeof settlementValidator>;
export type FailureSettlementInput = Infer<typeof failureSettlementInputValidator>;
export type RevisionCandidate = ReplayRequest["afterImages"][number];
export type ReplayFailureCode = (typeof REPLAY_FAILURE_CODES)[number];
export type ReplayFailure = {
  code: ReplayFailureCode;
  targets: Array<{ table: string; rowId: string }>;
  reason?: string;
  /** The admission law an `EMBEDDED_INADMISSIBLE` group broke. */
  refusal?: AdmissionCode;
  /** The `ConvexError` data an `EMBEDDED_REJECTED` handler threw. */
  data?: ConvexValue;
};

/**
 * A runtime identity as every request carries it. The contract id is any string here, so a
 * replica built against another contract reaches the handler, where `currentRuntime` answers it
 * `EMBEDDED_PROTOCOL_MISMATCH` rather than an untyped argument error.
 */
export const runtimeRequestValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.string(),
});

const replayValidator = v.object({
  /**
   * The mutation this replay was sent behind while that one was unanswered: a replay sent
   * straight to its function lands only once that one has.
   */
  after: v.optional(v.string()),
  /** Set by `embedded:push`, which settles the replay whatever its outcome. */
  settle: v.optional(v.literal(true)),
  replicaId: v.string(),
  /** The root the replica was first minted as, which a reclaim keeps: what owns its actors. */
  replicaRoot: v.string(),
  commitSeq: v.int64(),
  consumedSeq: v.int64(),
  mutationId: v.string(),
  replayId: v.string(),
  logicalFingerprint: v.string(),
  runtime: runtimeRequestValidator,
  mutationTime: v.number(),
  randomSeed: v.string(),
  inserts: v.array(
    v.object({
      mutationId: v.string(),
      ordinal: v.number(),
      table: v.string(),
      /** The id the device minted for the row, which names it inside collaborative values. */
      localId: v.optional(v.string()),
    }),
  ),
  reads: v.array(readWitnessValidator),
  schedules: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
  uploads: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
  merge: v.array(mergeEffectValidator),
  revisionCheckpoints: v.array(
    v.union(
      v.object({
        ordinal: v.number(),
        operation: v.union(v.literal("create"), v.literal("retain")),
        table: v.string(),
        rowId: v.string(),
      }),
      // A restore of a refused write carries the revision its device restored: the deployment
      // never holds a write it denied.
      v.object({
        ordinal: v.number(),
        operation: v.literal("restore"),
        table: v.string(),
        rowId: v.string(),
        revision: revisionValidator,
      }),
    ),
  ),
});

const afterImagesValidator = v.array(
  v.union(
    v.object({
      content: v.literal("value"),
      table: v.string(),
      rowId: v.string(),
      value: v.any(),
      /** The collaborative values the write left, which a refused write's revision restores. */
      collaborative: v.optional(v.record(v.string(), v.any())),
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
  carried: Array<{ effectId: ArrayBuffer; rowId: string }>,
  settlement: Settlement,
): Settlement {
  if (carried.length === 0 || settlement.merge.length === 0) return settlement;
  const rows = new Map(carried.map((effect) => [unbuffer(effect.effectId), effect.rowId]));
  return {
    ...settlement,
    merge: settlement.merge.map((effect) => ({
      ...effect,
      rowId: rows.get(unbuffer(effect.effectId)) ?? effect.rowId,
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
    if (!Value.equal(projectWireDoc(placements, candidate.table, value), value)) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image contains non-replicated fields for ${candidate.table}.`,
      });
    }
    const merge = placements.merge[candidate.table] ?? [];
    for (const field of Object.keys(candidate.collaborative ?? {})) {
      if (!merge.includes(field)) {
        throw new ConvexError({
          code: "EMBEDDED_AFTER_IMAGE",
          message: `After-image names ${candidate.table}.${field} as collaborative.`,
        });
      }
    }
  }
}

/** The device's inserts as the deployment's run settles them. */
export type InsertMatch = {
  /** Each device insert the run made a row for, by the device's ordinal. */
  readonly taken: ReadonlyArray<{ ordinal: number; table: string; id: string; localId?: string }>;
  /** The local id of each device insert the run made no row for: the device drops that row. */
  readonly dropped: ReadonlySet<string>;
};

/**
 * Matches the device's inserts to the run's: within each table the device's take the run's in
 * order, except that where the run made more rows of a table than the device did, a device insert
 * whose seeds a later run row holds takes the first such row: a run that inserts a row the device never did
 * (a block another writer removed, made again) ahead of the device's own still gives the device's
 * seed the row holding its value. The run wins, so a
 * device insert left over names a row the deployment never made, and a run insert left over is
 * the deployment's own row, which reaches every device by sync.
 */
export function matchInserts(
  mutationId: string,
  expected: ReplayRequest["inserts"],
  actual: ReadonlyArray<{ table: string; id: string }>,
  seeds: (localId: string) => readonly Seed[] | undefined = () => undefined,
  seeded: readonly Seeded[] = [],
): InsertMatch {
  if (
    expected.some((insert, index) => insert.mutationId !== mutationId || insert.ordinal !== index)
  )
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "A replay's inserts must be its own mutation's ordinals, in order.",
    );
  const made = new Map<string, string[]>();
  for (const { table, id } of actual) {
    const rows = made.get(table);
    if (rows === undefined) made.set(table, [id]);
    else rows.push(id);
  }
  const counts = new Map<string, number>();
  for (const { table } of expected) counts.set(table, (counts.get(table) ?? 0) + 1);
  let index: Seeds | undefined;
  const used = new Set<string>();
  /** Each table's first run row no device insert has taken. */
  const first = new Map<string, number>();
  const taken: Array<{ ordinal: number; table: string; id: string; localId?: string }> = [];
  const dropped = new Set<string>();
  for (const { ordinal, table, localId } of expected) {
    const rows = made.get(table) ?? [];
    // Only a run that made more rows of the table than the device did has one to skip.
    const extra = rows.length > (counts.get(table) ?? 0);
    const held = localId === undefined || !extra ? undefined : seeds(localId);
    index ??= held === undefined ? undefined : new Seeds(actual, seeded);
    const fitting = held === undefined ? undefined : index?.first(table, held, used);
    let at = first.get(table) ?? 0;
    while (at < rows.length && used.has(rows[at] ?? "")) at += 1;
    first.set(table, at);
    const id = fitting ?? rows[at];
    if (id !== undefined) {
      used.add(id);
      taken.push({ ordinal, table, id, ...(localId === undefined ? {} : { localId }) });
    } else if (localId !== undefined) dropped.add(localId);
  }
  return { taken, dropped };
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
  refusal?: AdmissionCode,
  disclosed?: { readonly data?: ConvexValue },
): ConvexError<{
  kind: string;
  code: string;
  message: string;
  targets: Array<{ table: string; rowId: string }>;
}> {
  return new ConvexError({
    kind: "embeddedReplayFailure",
    code,
    message: REPLAY_FAILURE_MESSAGES[code],
    targets: changes.map(({ table, rowId }) => ({ table, rowId })),
    ...(reason === undefined ? {} : { reason }),
    ...(refusal === undefined ? {} : { refusal }),
    ...(disclosed !== undefined && "data" in disclosed ? { data: disclosed.data } : {}),
  });
}

/**
 * The replay failure a `ConvexError` carries, or `null`. `framed` accepts only the replicated
 * mutation's own refusal; an application handler that throws a failure code is a plain rejection.
 */
export function replayFailureOf(error: unknown, framed: boolean): ReplayFailure | null {
  const data = convexErrorData(error);
  if (data === null || (framed && data.kind !== "embeddedReplayFailure")) return null;
  const code = REPLAY_FAILURE_CODES.find((known) => known === data.code);
  if (code === undefined) return null;
  const targets = Array.isArray(data.targets)
    ? data.targets.flatMap((target) => {
        const { table, rowId } = record(target) ?? {};
        return typeof table === "string" && typeof rowId === "string" ? [{ table, rowId }] : [];
      })
    : [];
  const refusal = ADMISSION_CODES.find((known) => known === data.refusal);
  return {
    code,
    targets,
    ...(typeof data.reason === "string" ? { reason: data.reason } : {}),
    ...(refusal === undefined ? {} : { refusal }),
    ...("data" in data ? { data: Value.check(data.data) } : {}),
  };
}

export function convexErrorData(error: unknown): Record<string, unknown> | null {
  return error instanceof ConvexError ? (record(error.data) ?? null) : null;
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
