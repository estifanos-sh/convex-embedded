import { v } from "convex/values";

export const revValidator = v.object({
  revId: v.string(),
  groupId: v.string(),
  table: v.string(),
  rowId: v.id("documents"),
  origin: v.union(
    v.literal("savepoint"),
    v.literal("conflict"),
    v.literal("rejected"),
    v.literal("displaced"),
    v.literal("delete"),
  ),
  status: v.union(v.literal("active"), v.literal("retained")),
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
