import { v } from "convex/values";
import type { Disclose } from "../../../../docs/spec/fields/feeds.yaml";

/**
 * A replicated row's sync state as a page carries it ({@link Disclose}): its lineage id (the id
 * the replica that inserted it offline minted, else its hosted id), and for each collaborative
 * field its `fieldRef`, and for one the page's run built, the seq its head stands at and the
 * capability the page discloses, which the field's feed and snapshot require: none for a field at
 * seq 0 while the deployment holds no secret to seal one with. A field the run did not build
 * carries a seq only at seq 0.
 */
export const syncWireValidator = v.object({
  lineage: v.optional(v.string()),
  fields: v.array(
    v.object({
      field: v.string(),
      ref: v.string(),
      seq: v.optional(v.number()),
      cap: v.optional(v.string()),
    }),
  ),
});
