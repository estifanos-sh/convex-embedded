import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/unlanded";

/** Refuses every call, as an application refuses what its arguments do not allow. */
export const refuse = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (_ctx, { run, n }) => {
    throw new ConvexError({ code: "REFUSED", run, n });
  },
});
