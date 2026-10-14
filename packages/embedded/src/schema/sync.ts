import { v } from "convex/values";

/**
 * A replicated row's sync state as a page carries it (protocol §3.6): its lineage id (the id the
 * replica that inserted it offline minted, else its hosted id), and for each collaborative field
 * the page's run read, its `fieldRef`, the seq its head stands at and the capability the page
 * discloses, which the field's feed and snapshot require: none for a field at seq 0 while the
 * deployment holds no secret to seal one with.
 */
export const syncWireValidator = v.object({
  lineage: v.optional(v.string()),
  fields: v.array(
    v.object({ field: v.string(), ref: v.string(), seq: v.number(), cap: v.optional(v.string()) }),
  ),
});
