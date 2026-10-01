import { ConvexError, v, type Infer, type Value } from "convex/values";
import type {
  GenericDataModel,
  GenericDocument,
  GenericMutationCtx,
  IndexRange,
  IndexRangeBuilder,
} from "convex/server";

import { hashDocument, hashFields, hashValue } from "../lib/hash";
import { projectWireDoc } from "../schema/define";
import { disclosedFields } from "../schema/disclosure";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import type { QueryMergeDisclosure } from "./query";
import { boundedRejectionReason } from "./replay";

export const MAX_TRACKED_ROWS = 1_024;
const MAX_TRACKED_RANGES = 1_024;
const MAX_TRACKED_SCAN = 8_192;
const MAX_MERGE_WITNESSES = 8_192;

function refused(message: string): ConvexError<{ code: string; message: string }> {
  return new ConvexError({ code: "EMBEDDED_READ_WITNESS", message });
}

const readBoundValidator = v.object({
  field: v.string(),
  value: v.any(),
  inclusive: v.boolean(),
  commitTs: v.literal(true).optional(),
});

export const readWitnessValidator = v.union(
  v.object({
    kind: v.literal("point"),
    table: v.string(),
    rowId: v.string(),
    plainHash: v.string(),
    /** The top-level fields the mutation read or wrote, when it did not read the whole row. */
    fields: v.array(v.string()).optional(),
    merge: v.array(
      v.object({ field: v.string(), epoch: v.number(), cursor: v.string().optional() }),
    ),
  }),
  v.object({
    kind: v.literal("range"),
    table: v.string(),
    index: v.string(),
    equality: v.array(
      v.object({ field: v.string(), value: v.any(), commitTs: v.literal(true).optional() }),
    ),
    limit: v.number().optional(),
    lower: readBoundValidator.optional(),
    upper: readBoundValidator.optional(),
    order: v.union(v.literal("asc"), v.literal("desc")),
    membersHash: v.string(),
  }),
);

export type ReadWitness = Infer<typeof readWitnessValidator>;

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
  capture: Capture,
  { tableNames, mergeFields, placements }: Installation,
  witnesses: ReadWitness[],
  disclosure?: QueryMergeDisclosure,
): Promise<{
  conflict: boolean;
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
}> {
  const points = witnesses.filter(
    (witness): witness is Extract<ReadWitness, { kind: "point" }> => witness.kind === "point",
  );
  if (points.length > MAX_TRACKED_ROWS) {
    throw refused(`A mutation may carry at most ${MAX_TRACKED_ROWS} point witnesses.`);
  }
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
  for (const witness of points) {
    if (
      !tableNames.includes(witness.table) ||
      ctx.db.normalizeId(witness.table, witness.rowId) === null
    ) {
      throw refused("Point witness contains an invalid app-row address.");
    }
    const serverCurrent = await capture.known(witness.table, witness.rowId);
    const current =
      serverCurrent === null ? null : projectWireDoc(placements, witness.table, serverCurrent);
    const currentHash = await hashFields(
      current,
      witness.fields,
      mergeFields.get(witness.table)?.keys(),
    );
    if (witness.plainHash !== currentHash) {
      conflict = true;
      reason ??= boundedRejectionReason(
        `${witness.table}/${witness.rowId}: the mutation read plain hash ${witness.plainHash} but the deployment holds ${currentHash}: ${JSON.stringify(current)}`,
      );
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
        throw refused("Point witness addresses an undeclared merge field.");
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
    throw refused(
      `A mutation may carry at most ${MAX_MERGE_WITNESSES} merge read witnesses; this one carries ${merge.length}. Read fewer collaborative fields per mutation, or split it into several mutations.`,
    );
  }
  const ranges = witnesses.filter(
    (witness): witness is Extract<ReadWitness, { kind: "range" }> => witness.kind === "range",
  );
  if (ranges.length > MAX_TRACKED_RANGES) {
    throw refused(`A mutation may carry at most ${MAX_TRACKED_RANGES} range witnesses.`);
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
      const { limit = MAX_TRACKED_ROWS + 1 } = witness;
      if (
        witness.limit !== undefined &&
        (!Number.isSafeInteger(limit) || limit < 0 || limit > MAX_TRACKED_ROWS)
      ) {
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
        if ((await hashValue(members)) !== witness.membersHash) conflict = true;
      }
    } catch {
      unsupported = true;
    }
  }
  return { conflict, ...(reason === undefined ? {} : { reason }), merge, unsupported };
}
