import {
  componentsGeneric,
  internalMutationGeneric,
  internalQueryGeneric,
  makeFunctionReference,
  mutationGeneric,
} from "convex/server";
import { v } from "convex/values";

/** Bench-only: `k` do-nothing nested contexts in one mutation, a line logged as each returns. */

const idle = componentsGeneric().idle.noop;
const own = {
  write: makeFunctionReference<"mutation", Record<string, never>, null>("ctxcost:write"),
  read: makeFunctionReference<"query", Record<string, never>, null>("ctxcost:read"),
  heavy: makeFunctionReference<"mutation", Record<string, never>, null>("ctxheavy:write"),
};

export const write = internalMutationGeneric({
  args: {},
  returns: v.null(),
  handler: async () => null,
});

export const read = internalQueryGeneric({
  args: {},
  returns: v.null(),
  handler: async () => null,
});

export const open = mutationGeneric({
  args: {
    arm: v.union(
      v.literal("app-mutation"),
      v.literal("app-query"),
      v.literal("component-mutation"),
      v.literal("component-query"),
      v.literal("heavy-mutation"),
    ),
    k: v.number(),
    nonce: v.number(),
  },
  returns: v.null(),
  handler: async (ctx, { arm, k }) => {
    console.log("embedded-bench-ctx", arm, k, -1);
    for (let at = 0; at < k; at += 1) {
      if (arm === "app-mutation") await ctx.runMutation(own.write, {});
      else if (arm === "app-query") await ctx.runQuery(own.read, {});
      else if (arm === "heavy-mutation") await ctx.runMutation(own.heavy, {});
      else if (arm === "component-mutation") await ctx.runMutation(idle.write, {});
      else await ctx.runQuery(idle.read, {});
      console.log("embedded-bench-ctx", arm, k, at);
    }
    return null;
  },
});
