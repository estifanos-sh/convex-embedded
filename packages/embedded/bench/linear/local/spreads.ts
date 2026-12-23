import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local";

const placed = makeFunctionReference<"mutation">("spreads:place");

/** Places a child under `run`'s first row from a device action, as the notes demo's `image`. */
export const place = local.action({
  args: { run: v.string() },
  handler: async (ctx, { run }): Promise<null> => {
    await ctx.runMutation(placed, { run });
    return null;
  },
});

const repaid = makeFunctionReference<"mutation">("vaults:repay");

/** Sets `secret`'s pay from a device action, the nested write's pay a sealed argument. */
export const repay = local.action({
  args: { secret: v.string(), vault: v.string(), run: v.string(), salary: v.number() },
  handler: async (ctx, { secret, vault, run, salary }): Promise<null> => {
    await ctx.runMutation(repaid, { secret, vault, run, pay: { owner: "alice", salary } });
    return null;
  },
});

const divulged = makeFunctionReference<"mutation">("vaults:divulged");

/** Runs a mutation from a device action that opens `secret`'s pay and throws an error quoting it. */
export const divulge = local.action({
  args: { secret: v.string() },
  handler: async (ctx, { secret }): Promise<null> => {
    await ctx.runMutation(divulged, { secret });
    return null;
  },
});
