import { ConvexError, v, type Value } from "convex/values";
import type {
  GenericDataModel,
  GenericDocument,
  GenericMutationCtx,
  IndexRange,
  IndexRangeBuilder,
} from "convex/server";

import { pointReadWitnessValidator, readBoundValidator } from "../component/model";
import { hashDocument, hashValue } from "../lib/hash";
import { projectWireDoc } from "../schema/define";
import { disclosedFields } from "../schema/disclosure";
import type { WriteCapture } from "./capture";
import type { Installation } from "./installation";
import type { QueryMergeDisclosure } from "./query";
import { boundedRejectionReason } from "./replay";

export const MAX_TRACKED_ROWS = 1_024;
const MAX_TRACKED_RANGES = 1_024;
const MAX_TRACKED_SCAN = 8_192;
const MAX_MERGE_WITNESSES = 8_192;

export type ReadWitness =
  | {
      kind: "point";
      table: string;
      rowId: string;
      plainHash: string;
      merge: Array<{
        field: string;
        epoch: number;
        cursor?: string;
      }>;
    }
  | {
      kind: "range";
      table: string;
      index: string;
      equality: Array<{ field: string; value: Value; commitTs?: true }>;
      limit?: number;
      lower?: { field: string; value: Value; inclusive: boolean; commitTs?: true };
      upper?: { field: string; value: Value; inclusive: boolean; commitTs?: true };
      order: "asc" | "desc";
      membersHash: string;
    };

export const readWitnessValidator = v.union(
  pointReadWitnessValidator,
  v.object({
    kind: v.literal("range"),
    table: v.string(),
    index: v.string(),
    equality: v.array(
      v.object({ field: v.string(), value: v.any(), commitTs: v.optional(v.literal(true)) }),
    ),
    limit: v.optional(v.number()),
    lower: v.optional(readBoundValidator),
    upper: v.optional(readBoundValidator),
    order: v.union(v.literal("asc"), v.literal("desc")),
    membersHash: v.string(),
  }),
);

/**
 * Convex types an index range builder by the static shape of one index; a read witness names its
 * index and bounds at runtime, so the same builder is driven through this shape-free view of it.
 */
interface DynamicRange extends IndexRange {
  eq(field: string, value: Value): DynamicRange;
  gt(field: string, value: Value): DynamicRange;
  gte(field: string, value: Value): DynamicRange;
  lt(field: string, value: Value): IndexRange;
  lte(field: string, value: Value): IndexRange;
}

function witnessRange(
  builder: IndexRangeBuilder<GenericDocument, string[]>,
  witness: Extract<ReadWitness, { kind: "range" }>,
  commitTs: Value,
): IndexRange {
  const bound = (edge: { value: Value; commitTs?: true }): Value =>
    edge.commitTs === true ? commitTs : edge.value;
  let range = builder as DynamicRange;
  for (const equality of witness.equality) range = range.eq(equality.field, bound(equality));
  if (witness.lower !== undefined) {
    range = witness.lower.inclusive
      ? range.gte(witness.lower.field, bound(witness.lower))
      : range.gt(witness.lower.field, bound(witness.lower));
  }
  if (witness.upper === undefined) return range;
  return witness.upper.inclusive
    ? range.lte(witness.upper.field, bound(witness.upper))
    : range.lt(witness.upper.field, bound(witness.upper));
}

export async function inspectWitnesses(
  ctx: GenericMutationCtx<GenericDataModel>,
  capture: WriteCapture,
  { tableNames, mergeFields, placements }: Installation,
  witnesses: ReadWitness[],
  disclosure?: QueryMergeDisclosure,
): Promise<{
  conflict: boolean;
  conflicts: Array<{ table: string; rowId: string }>;
  /** What the first conflicting witness saw against what the deployment holds, for the settlement. */
  reason?: string;
  merge: Array<{
    table: string;
    rowId: string;
    field: string;
    epoch: number;
    cursor?: string;
    genesis: boolean;
  }>;
  unsupported: boolean;
  verifiedPoints: Array<{ table: string; rowId: string }>;
}> {
  const points = witnesses.filter(
    (witness): witness is Extract<ReadWitness, { kind: "point" }> => witness.kind === "point",
  );
  if (points.length > MAX_TRACKED_ROWS) {
    throw new ConvexError({
      code: "EMBEDDED_READ_WITNESS",
      message: `A mutation may carry at most ${MAX_TRACKED_ROWS} point witnesses.`,
    });
  }
  const conflicts: Array<{ table: string; rowId: string }> = [];
  let conflict = false;
  let reason: string | undefined;
  const merge: Array<{
    table: string;
    rowId: string;
    field: string;
    epoch: number;
    cursor?: string;
    genesis: boolean;
  }> = [];
  const verifiedPoints: Array<{ table: string; rowId: string }> = [];
  for (const witness of points) {
    if (
      !tableNames.includes(witness.table) ||
      ctx.db.normalizeId(witness.table, witness.rowId) === null
    ) {
      throw new ConvexError({
        code: "EMBEDDED_READ_WITNESS",
        message: "Point witness contains an invalid app-row address.",
      });
    }
    const serverCurrent = await capture.known(witness.table, witness.rowId);
    const current =
      serverCurrent === null ? null : projectWireDoc(placements, witness.table, serverCurrent);
    const currentHash = await hashDocument(current, mergeFields.get(witness.table)?.keys());
    if (witness.plainHash !== currentHash) {
      conflict = true;
      conflicts.push({ table: witness.table, rowId: witness.rowId });
      reason ??= boundedRejectionReason(
        `${witness.table}/${witness.rowId}: the mutation read plain hash ${witness.plainHash} but the deployment holds ${currentHash}: ${JSON.stringify(current)}`,
      );
    } else {
      verifiedPoints.push({ table: witness.table, rowId: witness.rowId });
    }
    // A field the handler cannot read cannot have shaped the mutation, so its witness is not
    // verified: verifying one means reading the field's newest effects, which contends with
    // every concurrent write to that field.
    const disclosed = new Set(
      disclosedFields(disclosure, witness.table, [
        ...(mergeFields.get(witness.table)?.keys() ?? []),
      ]),
    );
    for (const field of witness.merge) {
      if (mergeFields.get(witness.table)?.has(field.field) !== true) {
        throw new ConvexError({
          code: "EMBEDDED_READ_WITNESS",
          message: "Point witness addresses an undeclared merge field.",
        });
      }
      if (!disclosed.has(field.field)) continue;
      merge.push({
        table: witness.table,
        rowId: witness.rowId,
        ...field,
        genesis: field.epoch === 0 && field.cursor === undefined,
      });
    }
  }
  if (merge.length > MAX_MERGE_WITNESSES) {
    throw new ConvexError({
      code: "EMBEDDED_READ_WITNESS",
      message: `A mutation may carry at most ${MAX_MERGE_WITNESSES} merge read witnesses; this one carries ${merge.length}. Read fewer collaborative fields per mutation, or split it into several mutations.`,
    });
  }
  const ranges = witnesses.filter(
    (witness): witness is Extract<ReadWitness, { kind: "range" }> => witness.kind === "range",
  );
  if (ranges.length > MAX_TRACKED_RANGES) {
    throw new ConvexError({
      code: "EMBEDDED_READ_WITNESS",
      message: `A mutation may carry at most ${MAX_TRACKED_RANGES} range witnesses.`,
    });
  }
  let budget = MAX_TRACKED_SCAN - points.length;
  let unsupported = false;
  for (const witness of ranges) {
    if (
      !tableNames.includes(witness.table) ||
      witness.index === undefined ||
      !placements.indexes[witness.table]?.replicated.includes(witness.index)
    ) {
      unsupported = true;
      continue;
    }
    try {
      const limit = witness.limit ?? MAX_TRACKED_ROWS + 1;
      if (!Number.isSafeInteger(limit) || limit < 0 || limit > MAX_TRACKED_ROWS) {
        unsupported = true;
        continue;
      }
      if (limit > budget) {
        unsupported = true;
        continue;
      }
      const rows = await ctx.db
        .query(witness.table)
        .withIndex(witness.index, (builder) => witnessRange(builder, witness, ctx.db.vars.commitTs))
        .order(witness.order)
        .take(limit);
      budget -= rows.length;
      if (rows.length > MAX_TRACKED_ROWS) {
        unsupported = true;
      } else {
        const members = await Promise.all(
          rows.map(async (row) => {
            const wire = projectWireDoc(placements, witness.table, row);
            return {
              id: wire._id,
              hash: await hashDocument(wire, mergeFields.get(witness.table)?.keys()),
            };
          }),
        );
        if ((await hashValue(members)) !== witness.membersHash) {
          conflict = true;
          conflicts.push(
            ...members.flatMap(({ id }) =>
              typeof id === "string" ? [{ table: witness.table, rowId: id }] : [],
            ),
          );
        }
      }
    } catch {
      unsupported = true;
    }
  }
  return {
    conflict,
    conflicts,
    ...(reason === undefined ? {} : { reason }),
    merge,
    unsupported,
    verifiedPoints,
  };
}
