import { CommitTsPlaceholder, v, type Infer } from "convex/values";

import { record } from "../lib/record";

/**
 * The field a replicated row keeps its sync state in on the deployment, reserved from
 * applications: the lineage id of a row a replica inserted offline, and each collaborative
 * field's lineage key and the commit of its newest group. A page answers from its rows alone, and
 * a replica whose field is behind that commit pulls the field's history.
 */
export const SYNC_FIELD = "embeddedSync";

export const syncValidator = v.object({
  lineage: v.optional(v.string()),
  fields: v.array(
    v.object({ field: v.string(), lineage: v.bytes(), cursor: v.optional(v.commitTs()) }),
  ),
});

export type Sync = Infer<typeof syncValidator>;

/** A row's sync state as the deployment wrote it, or `undefined` for a row that holds none. */
export function decodeSync(value: unknown): Sync | undefined {
  const sync = record(value);
  if (sync === undefined || !Array.isArray(sync.fields)) return undefined;
  const fields = sync.fields.flatMap((entry: unknown) => {
    const at = record(entry);
    if (typeof at?.field !== "string" || !(at.lineage instanceof ArrayBuffer)) return [];
    // Read back inside the mutation that wrote it, a cursor is still the commit's placeholder.
    const cursor =
      typeof at.cursor === "bigint" || at.cursor instanceof CommitTsPlaceholder
        ? { cursor: at.cursor }
        : {};
    return [{ field: at.field, lineage: at.lineage, ...cursor }];
  });
  return { ...(typeof sync.lineage === "string" ? { lineage: sync.lineage } : {}), fields };
}

/** A row's sync state as a page carries it, each cursor as the log spells it. */
export const syncWireValidator = v.object({
  lineage: v.optional(v.string()),
  fields: v.array(
    v.object({ field: v.string(), lineage: v.bytes(), cursor: v.optional(v.string()) }),
  ),
});
