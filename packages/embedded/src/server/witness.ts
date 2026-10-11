import { ConvexError, v, type Infer } from "convex/values";
import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import type { Installation } from "./installation";
import { LIMITS } from "../lib/limits";

function refused(message: string): ConvexError<{ code: string; message: string }> {
  return new ConvexError({ code: "EMBEDDED_READ_WITNESS", message });
}

/** The collaborative fields of one row a mutation read without writing, as its device held them. */
export const readWitnessValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  merge: v.array(v.object({ field: v.string(), cursor: v.int64().optional() })),
});

export type ReadWitness = Infer<typeof readWitnessValidator>;

export type MergeWitness = {
  table: string;
  rowId: string;
  field: string;
  cursor?: bigint;
  genesis: boolean;
};

/** The merge witnesses a replay carries, each addressing a declared collaborative field. */
export function mergeWitnesses(
  ctx: GenericMutationCtx<GenericDataModel>,
  { tableNames, mergeFields }: Installation,
  witnesses: ReadWitness[],
): MergeWitness[] {
  const merge: MergeWitness[] = [];
  for (const witness of witnesses) {
    if (
      !tableNames.includes(witness.table) ||
      ctx.db.normalizeId(witness.table, witness.rowId) === null
    ) {
      throw refused("Read witness contains an invalid app-row address.");
    }
    for (const field of witness.merge) {
      if (mergeFields.get(witness.table)?.has(field.field) !== true) {
        throw refused("Read witness addresses an undeclared merge field.");
      }
      merge.push({
        table: witness.table,
        rowId: witness.rowId,
        ...field,
        genesis: field.cursor === undefined,
      });
    }
  }
  if (merge.length > LIMITS.mergeWitnesses) {
    throw refused(
      `A mutation may carry at most ${LIMITS.mergeWitnesses} merge read witnesses; this one carries ${merge.length}. Read fewer collaborative fields per mutation, or split it into several mutations.`,
    );
  }
  return merge;
}
