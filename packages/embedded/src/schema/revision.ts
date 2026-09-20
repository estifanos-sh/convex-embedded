import { type Infer, v } from "convex/values";

/** Why a revision was taken. */
export const revisionOriginValidator = v.union(
  v.literal("savepoint"),
  v.literal("conflict"),
  v.literal("rejected"),
  v.literal("displaced"),
  v.literal("delete"),
);

/** Whether a revision is the row's current one or a retained earlier one. */
export const revisionStatusValidator = v.union(v.literal("active"), v.literal("retained"));

/**
 * One retained revision of a replicated row, as the `rev` component returns it: what a hosted
 * function that forwards a revision declares as its `returns`.
 */
export const revisionValidator = v.object({
  revId: v.string(),
  groupId: v.string(),
  table: v.string(),
  rowId: v.string(),
  origin: revisionOriginValidator,
  status: revisionStatusValidator,
  parentRevId: v.optional(v.string()),
  createdAt: v.number(),
  deleted: v.boolean(),
  value: v.optional(v.any()),
  merge: v.array(
    v.object({
      field: v.string(),
      kind: v.union(v.literal("text"), v.literal("count"), v.literal("doc"), v.literal("set")),
      hash: v.string(),
    }),
  ),
});

/** One page of revisions, as `rev.list` returns it. */
export const revisionPageValidator = v.object({
  page: v.array(revisionValidator),
  isDone: v.boolean(),
  continueCursor: v.string(),
});

/** One retained revision of a replicated row. */
export type EmbeddedRevision = Infer<typeof revisionValidator>;
