import { type Infer, v } from "convex/values";

/** Why a revision was taken. */
export const revisionOriginValidator = v.union(
  v.literal("savepoint"),
  v.literal("rejected"),
  v.literal("displaced"),
  v.literal("delete"),
);

/** Why the deployment refused the write a `rejected` revision keeps. */
export const revisionCodeValidator = v.union(
  v.literal("EMBEDDED_REJECTED"),
  v.literal("EMBEDDED_INADMISSIBLE"),
  v.literal("EMBEDDED_REPLAY_RECLAIMED"),
);

/** Whether a revision is the row's current one or a retained earlier one. */
export const revisionStatusValidator = v.union(v.literal("active"), v.literal("retained"));

/**
 * One retained revision of a replicated row, as the `rev` component returns it: what a hosted
 * function that forwards a revision declares as its `returns`.
 */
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

/** One page of revisions, as `rev.list` returns it. */
export const revisionPageValidator = v.object({
  page: v.array(revisionValidator),
  isDone: v.boolean(),
  continueCursor: v.string(),
  splitCursor: v.optional(v.union(v.string(), v.null())),
  pageStatus: v.optional(
    v.union(v.literal("SplitRecommended"), v.literal("SplitRequired"), v.null()),
  ),
});

/** One retained revision of a replicated row. */
export type EmbeddedRevision = Infer<typeof revisionValidator>;
