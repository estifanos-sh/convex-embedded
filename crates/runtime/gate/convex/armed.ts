// docs/spec/runtime/engine.yaml, Gate, Memory
import { makeFunctionReference, mutationGeneric } from "convex/server";

import { mutation } from "./lib.ts";

export const armed = { on: false };

export const arm = mutation(async () => {
  armed.on = true;
  return null;
});

export const blame = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const held: { at: number; text: string }[] = [];
    try {
      for (let at = 0; ; at++) held.push({ at, text: String(at).repeat(16) });
    } catch {
      held.length = 0;
    }
    return await ctx.runQuery(makeFunctionReference<"query">("hoard:count"));
  },
});
