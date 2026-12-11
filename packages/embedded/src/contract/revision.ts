import type { Validators } from "../../../../docs/spec/mutations/revisions.yaml";
import { type Infer, v } from "convex/values";

/** {@link Validators} */
export const revisionOriginValidator = v.union(
  v.literal("savepoint"),
  v.literal("rejected"),
  v.literal("displaced"),
  v.literal("delete"),
);

/** {@link Validators} */
export const revisionCodeValidator = v.union(
  v.literal("EMBEDDED_REJECTED"),
  v.literal("EMBEDDED_INADMISSIBLE"),
  v.literal("EMBEDDED_REPLAY_RECLAIMED"),
);

/** {@link Validators} */
export const revisionStatusValidator = v.union(v.literal("active"), v.literal("retained"));

/** {@link Validators} */
export const revisionValidator = v.object({
  revId: v.string(),
  mutationId: v.string(),
  table: v.string(),
  rowId: v.string(),
  origin: revisionOriginValidator,
  status: revisionStatusValidator,
  parentRevId: v.string().optional(),
  createdAt: v.number(),
  deleted: v.boolean(),
  value: v.any().optional(),
  code: revisionCodeValidator.optional(),
  data: v.any().optional(),
});

/** {@link Validators} */
export const revisionPageValidator = v.object({
  page: v.array(revisionValidator),
  isDone: v.boolean(),
  continueCursor: v.string(),
  splitCursor: v.optional(v.union(v.string(), v.null())),
  pageStatus: v.optional(
    v.union(v.literal("SplitRecommended"), v.literal("SplitRequired"), v.null()),
  ),
});

/** {@link Validators} */
export type EmbeddedRevision = Infer<typeof revisionValidator>;
