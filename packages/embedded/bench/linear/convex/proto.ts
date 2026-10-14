import { makeFunctionReference, mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

import { components } from "../../../../../demos/app/convex/_generated/api";

// The proto harness's hosted functions (`bench/proto.ts`): a field's seed and counts, the push held
// to a small budget, and the platform floor. Its keystrokes are `keystrokes.ts`'s replicated
// mutations. The plain functions use the generic builders, as the bench app deploys without
// codegen.

/** Append `chars` characters in runs of `run` to a field nothing has written yet. */
export const seed = mutationGeneric({
  args: { field: v.string(), chars: v.number(), run: v.number() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.sequencer.seed, args),
});

/**
 * A batch pushed through `embedded:push` held to a small read budget, so a batch of more than a few
 * records splits (`proto-split`).
 */
export const pushUnder = mutationGeneric({
  args: { request: v.any(), documentsRead: v.number() },
  handler: (ctx, { request, documentsRead }) =>
    ctx.runMutation(
      makeFunctionReference<"mutation", { request: unknown }, unknown>("embedded:push"),
      { request },
      { transactionLimits: { documentsRead } },
    ),
});

/**
 * Release every pin of a replica, as a reclaim of its writer does: `drain-text` releases its
 * returning device's, so the field collects the base its offline records stand on.
 */
export const unpin = mutationGeneric({
  args: { replicaId: v.string() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.sequencer.unpin, args),
});

/** The platform floor (`proto-floor`): a mutation that does nothing. */
export const floorEmpty = mutationGeneric({ args: {}, handler: () => null });

/** The platform floor: `depth` nested `ctx.runMutation` calls of `floorEmpty`, one after another. */
export const floorNested = mutationGeneric({
  args: { depth: v.number() },
  handler: async (ctx, { depth }) => {
    for (let at = 0; at < depth; at += 1)
      await ctx.runMutation(makeFunctionReference<"mutation">("proto:floorEmpty"), {});
    return null;
  },
});

/** The platform floor: one row written, as small as a write is. */
export const floorWrite = mutationGeneric({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    await ctx.db.insert("floor", { n });
    return null;
  },
});

/** The platform floor: the newest row, which a second client's subscription watches. */
export const floorLatest = queryGeneric({
  args: {},
  handler: async (ctx) => {
    const row = await ctx.db.query("floor").order("desc").first();
    return typeof row?.["n"] === "number" ? row["n"] : null;
  },
});

export const stats = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.stats, args),
});

/** What a page that read the field discloses of it: the bench's devices are signed out. */
export const disclose = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.disclose, args),
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;
