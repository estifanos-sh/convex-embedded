/**
 * The `paired` stage's deployment writes (`bench/core/src/scale/paired.rs`), run by the oracle's
 * socket through the bench application's replicated builders as another client's mutation: a room
 * row's audience field written again by the deployment's own code, so its cell takes a synthesized
 * source beside the frame that inserted the row (docs/spec/sync/peers.yaml, Ranked), the row's
 * last cell by name naming the unit's second source; and the audience row itself written again,
 * its own room's row, whose unit the deployment renders as it does a room table's
 * (docs/spec/sync/peers.yaml, Projected).
 */
import { v } from "convex/values";

import { replicated } from "../linear/convex/_embedded/vaults";

/** The secret `id`'s vault written again as it stands. */
export const touch = replicated.mutation({
  args: { id: v.id("secrets") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get("secrets", id);
    if (row !== null) await ctx.db.patch("secrets", id, { vault: row.vault });
    return null;
  },
});

/** The vault `id`'s run written again as it stands. */
export const rename = replicated.mutation({
  args: { id: v.id("vaults") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get("vaults", id);
    if (row !== null) await ctx.db.patch("vaults", id, { run: row.run });
    return null;
  },
});
