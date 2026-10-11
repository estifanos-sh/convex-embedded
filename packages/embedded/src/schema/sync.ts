import { v } from "convex/values";

/**
 * A replicated row's sync state as a page carries it, which the component keeps: the lineage id
 * of a row a replica inserted offline, and each collaborative field's lineage key and the commit
 * of its newest group. A replica whose field is behind that commit pulls the field's history.
 */
export const syncWireValidator = v.object({
  lineage: v.optional(v.string()),
  fields: v.array(
    v.object({ field: v.string(), lineage: v.bytes(), cursor: v.optional(v.int64()) }),
  ),
});
