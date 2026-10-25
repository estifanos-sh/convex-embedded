import { ConvexError, v } from "convex/values";

import { replicated } from "./embeddedTransport/ceilings.replicated";

// The `ceiling` check (`bench/ceiling.ts`): a replicated mutation whose inserts bring its record's
// replay to a Convex limit (docs/laws/identity.md, Bounds).

/**
 * `rows` rows of the run, each a body of `bytes` characters but the last, of `last`. A `dry` run
 * throws once every insert is in, so it writes nothing and says only that the run fit.
 */
export const fill = replicated.mutation({
  args: {
    run: v.string(),
    rows: v.number(),
    bytes: v.number(),
    last: v.number(),
    dry: v.boolean(),
  },
  handler: async (ctx, { run, rows, bytes, last, dry }) => {
    for (let n = 0; n < rows; n++)
      await ctx.db.insert("ceilings", { run, n, body: "a".repeat(n === rows - 1 ? last : bytes) });
    if (dry) throw new ConvexError("fits");
    return null;
  },
});
