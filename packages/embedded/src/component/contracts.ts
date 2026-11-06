import { v } from "convex/values";

import { declaredValidator } from "./schema";
import { Owed } from "./sequenced/owed";
import { Secret } from "./sequenced/secret";
import { handlesValidator } from "./sequenced/handles";
import { Stamp } from "./stamp";
import { internalMutation, mutation, query } from "./server";
import type { Rotated } from "../../../../docs/spec/sync/drift.yaml";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";

/**
 * Where the component's state stands against this build's wire contract (`Stamp`), `stalled` for
 * a reset whose slice ended without scheduling the next, and `unsealed` for current state with no
 * secret yet, which a `reset` makes ({@link Sealed}).
 */
export const read = query({
  args: {},
  returns: v.union(
    v.literal("current"),
    v.literal("resetting"),
    v.literal("stalled"),
    v.literal("stale"),
    v.literal("unsealed"),
  ),
  handler: async (ctx) => {
    const standing = await new Stamp(ctx.db).read();
    if (standing === "current")
      return (await Secret.find(ctx.db)) === undefined ? "unsealed" : standing;
    return standing === "resetting" && (await Stamp.stalled(ctx.db)) ? "stalled" : standing;
  },
});

/** The state's epoch (`Stamp.epoch`), which an identity read answers beside the standing. */
export const epoch = query({
  args: {},
  returns: v.union(v.object({ id: v.string(), first: v.boolean() }), v.null()),
  handler: async (ctx) => await new Stamp(ctx.db).epoch(),
});

/**
 * Begins the reset of state another wire contract wrote, or schedules its slice again when the one
 * scheduled ended without scheduling the next; nothing once the state is current. A device whose
 * identity read answers `resetting` calls it, and waits for that read to answer again.
 */
export const reset = mutation({
  args: { handles: v.optional(handlesValidator), declared: declaredValidator },
  returns: v.null(),
  handler: async (ctx, { handles, declared }) => {
    await Stamp.begin(ctx, handles, declared);
    await Stamp.revive(ctx, handles, declared);
    await new Owed(ctx, handles).check();
    return null;
  },
});

/** {@link Rotated} */
export const rotate = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.db.insert("epochs", {});
    await Secret.rotate(ctx.db);
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the component keeps
// no module state.
export const experimental_reuseContext = true;
