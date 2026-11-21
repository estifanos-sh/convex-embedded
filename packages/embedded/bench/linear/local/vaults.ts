import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local";

const write = makeFunctionReference<"mutation">("vaults:write");

/**
 * Writes row `n` of `vault` from a device action, its pay's owner `owner`: the action holds the
 * plaintext, and its `runMutation` records the write it seals (docs/spec/fields/sealed.yaml, Call).
 */
export const relay = local.action({
  args: { vault: v.id("vaults"), n: v.number(), owner: v.string() },
  handler: async (ctx, { vault, n, owner }): Promise<null> => {
    await ctx.runMutation(write, { vault, n, pay: { owner, salary: 1 } });
    return null;
  },
});
