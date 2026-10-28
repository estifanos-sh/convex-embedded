import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/embedded.generated";

const placed = makeFunctionReference<"mutation">("spreads:place");

/** Places a child under `run`'s first row from a device action, as the notes demo's `image`. */
export const place = local.action({
  args: { run: v.string() },
  handler: async (ctx, { run }): Promise<null> => {
    await ctx.runMutation(placed, { run });
    return null;
  },
});
