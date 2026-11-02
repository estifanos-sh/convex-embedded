import { internalMutationGeneric, internalQueryGeneric } from "convex/server";
import { v } from "convex/values";

import type { Elsewhere, Raw } from "../../../../../docs/spec/sync/drift.yaml";

/** A note's plain `run`, and its rich text's column when `body` is named ({@link Raw}). */
export const patch = internalMutationGeneric({
  args: { id: v.id("notes"), run: v.string(), body: v.optional(v.string()) },
  handler: async (ctx, { id, run, body }) => {
    await ctx.db.patch(id, body === undefined ? { run } : { run, body: { text: body, marks: [] } });
    return null;
  },
});

/** A note deleted without the replicated functions ({@link Elsewhere}). */
export const remove = internalMutationGeneric({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});

export const row = internalQueryGeneric({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

export const count = internalQueryGeneric({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("notes")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).length,
});
