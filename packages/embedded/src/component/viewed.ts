import { type Infer, v } from "convex/values";

import { revisionValidator } from "../contract/revision";
import { cutValidator } from "./sequenced/cut";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";

/** One revision checkpoint a device's run made, in run order ({@link Join}). */
export const checkpointValidator = v.union(
  v.object({
    ordinal: v.number(),
    operation: v.union(v.literal("create"), v.literal("retain")),
    table: v.string(),
    rowId: v.string(),
    insert: v.optional(v.number()),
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
);
export type Checkpoint = Infer<typeof checkpointValidator>;

/** {@link Join} */
export const viewedValidator = v.object({
  field: v.string(),
  started: v.boolean(),
  cuts: v.array(cutValidator),
  through: v.optional(v.array(cutValidator)),
  below: v.boolean(),
});
export type Viewed = Infer<typeof viewedValidator>;

/** A view of a record's field as its run answered it, by the row and the field's name. */
export const replayViewValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
  viewed: viewedValidator,
});
export type ReplayView = Infer<typeof replayViewValidator>;
