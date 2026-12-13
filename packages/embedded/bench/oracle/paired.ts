/**
 * The `paired` stage's deployment writes (`bench/core/src/scale/paired.rs`), run by the oracle's
 * socket through the bench application's replicated builders as another client's mutation: a room
 * row's audience field written again by the deployment's own code, so its cell takes a synthesized
 * source beside the frame that inserted the row (docs/spec/sync/peers.yaml, Ranked), the row's
 * last cell by name naming the unit's second source; and the audience row itself written again,
 * its own room's row, whose unit the deployment renders as it does a room table's
 * (docs/spec/sync/peers.yaml, Projected); and the audience row's tree pruned of a node a device
 * moved, so its push is rejected (docs/spec/sync/peers.yaml, Released).
 */
import { v } from "convex/values";

import { replicated } from "../linear/convex/_embedded/vaults";
import { pay } from "../linear/convex/schema";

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

/** The vault `id`'s keyed field set to `open` by the deployment's own code, as a deployment that
 * forges it would: its row root still states it keyed (docs/spec/sync/keys.yaml, Generation). */
export const unkey = replicated.mutation({
  args: { id: v.id("vaults") },
  handler: async (ctx, { id }) => {
    await ctx.db.patch("vaults", id, { kind: "open" });
    return null;
  },
});

/** Takes a pay sealed to `vault` and writes nothing: a keyless vault's plain pay is checked against
 * its inner validator where no write checks it (docs/spec/fields/sealed.yaml, Redacted). */
export const weigh = replicated.mutation({
  args: { vault: v.id("vaults"), pay },
  handler: () => null,
});

/** The secret `id`'s pay set back to `pay`, an envelope it held before, so a device's queued
 * computation over the pay it replaced is superseded at its replay. */
export const repay = replicated.mutation({
  args: { id: v.id("secrets"), vault: v.id("vaults"), pay },
  handler: async (ctx, { id, pay }) => {
    await ctx.db.patch("secrets", id, { pay });
    return null;
  },
});

/** The vault `id`'s tree without node `n`, so a device's queued move of it is refused at its
 * replay. */
export const prune = replicated.mutation({
  args: { id: v.id("vaults"), n: v.number() },
  handler: async (ctx, { id, n }) => {
    const row = await ctx.db.get("vaults", id);
    if (row !== null)
      await ctx.db.patch("vaults", id, {
        pages: (row.pages ?? []).filter((node) => node.n !== n),
      });
    return null;
  },
});
