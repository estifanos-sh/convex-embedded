import { internalMutationGeneric } from "convex/server";
import { v } from "convex/values";

import "./_embedded/ceilings";

/** `reused:set` importing what a generated module imports: the `ceiling` check's `plain` callee. */
export const set = internalMutationGeneric({
  args: { id: v.id("controlRows"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

export const experimental_reuseContext = true;
