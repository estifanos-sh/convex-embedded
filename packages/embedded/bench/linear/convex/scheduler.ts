import { actionGeneric, makeFunctionReference, mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

// The `reap` check's hold of the deployment's scheduler: Convex runs at most
// `SCHEDULED_JOB_EXECUTION_PARALLELISM` (8) scheduled jobs at once, and a scheduled action holds its
// slot until it returns (convex-backend `crates/application/src/scheduled_jobs/mod.rs`), so actions
// waiting for the release keep every job scheduled meanwhile, the component's among them, waiting.

const waiting = makeFunctionReference<"action">("scheduler:wait");
const starting = makeFunctionReference<"mutation">("scheduler:begun");
const ended = makeFunctionReference<"query">("scheduler:released");

export const hold = mutationGeneric({
  args: { count: v.number() },
  handler: async (ctx, { count }) => {
    for await (const gate of ctx.db.query("gates")) await ctx.db.delete(gate._id);
    for (let at = 0; at < count; at++) await ctx.scheduler.runAfter(0, waiting, {});
    return null;
  },
});

export const wait = actionGeneric({
  args: {},
  handler: async (ctx) => {
    await ctx.runMutation(starting, {});
    while (!(await ctx.runQuery(ended, {})))
      await new Promise((resolve) => setTimeout(resolve, 50));
    return null;
  },
});

export const begun = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await ctx.db.insert("gates", { kind: "begun" });
    return null;
  },
});

export const holding = queryGeneric({
  args: {},
  handler: async (ctx) =>
    (
      await ctx.db
        .query("gates")
        .withIndex("by_kind", (q) => q.eq("kind", "begun"))
        .collect()
    ).length,
});

export const released = queryGeneric({
  args: {},
  handler: async (ctx) =>
    (await ctx.db
      .query("gates")
      .withIndex("by_kind", (q) => q.eq("kind", "released"))
      .first()) !== null,
});

export const release = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await ctx.db.insert("gates", { kind: "released" });
    return null;
  },
});
