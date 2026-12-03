import { v } from "convex/values";

import { Reset } from "./reset";
import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { internalMutation, mutation, query } from "./server";
import type { Rotated } from "../../../../docs/spec/sync/drift.yaml";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Denied } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

/**
 * Where the component's state stands against this build's wire contract (`Stamp`), `stalled` for
 * a reset whose slice ended without scheduling the next, and `unsealed` for current state with no
 * secret yet, which a `reset` makes ({@link Sealed}).
 */
export const read = query({
  get args() {
    return {};
  },
  get returns() {
    return v.union(
      v.literal("current"),
      v.literal("resetting"),
      v.literal("stalled"),
      v.literal("stale"),
      v.literal("unsealed"),
    );
  },
  handler: async (ctx) => {
    const standing = await new Stamp(ctx.db).read();
    if (standing === "current")
      return (await Secret.find(ctx.db)) === undefined ? "unsealed" : standing;
    return standing === "resetting" && (await Stamp.stalled(ctx.db)) ? "stalled" : standing;
  },
});

/** The state's epoch (`Stamp.epoch`), which an identity read answers beside the standing. */
export const epoch = query({
  get args() {
    return {};
  },
  get returns() {
    return v.union(v.object({ id: v.string(), first: v.boolean() }), v.null());
  },
  handler: async (ctx) => await new Stamp(ctx.db).epoch(),
});

/** {@link Denied}: the answered records of each of `writers` (hex) resets cleared untold, which an
 * identity read naming the epoch answers beside it, by writer. */
export const denied = query({
  get args() {
    return { writers: v.array(v.string()) };
  },
  get returns() {
    return v.array(
      v.object({ writer: v.string(), field: v.string(), counter: v.number(), code: v.string() }),
    );
  },
  handler: async (ctx, { writers }) => {
    const out = [];
    for (const writer of new Set(writers))
      for (const denial of await Reset.denied(ctx.db, writer)) out.push({ writer, ...denial });
    return out;
  },
});

/**
 * Begins the reset of state another wire contract wrote, or schedules its slice again when the one
 * scheduled ended without scheduling the next; nothing once the state is current. A device whose
 * identity read answers `resetting` calls it, and waits for that read to answer again.
 */
export const reset = mutation({
  get args() {
    return {};
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx) => {
    await Stamp.begin(ctx);
    await Stamp.revive(ctx);
    return null;
  },
});

/** {@link Rotated} */
export const rotate = internalMutation({
  get args() {
    return {};
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx) => {
    await Stamp.next(ctx);
    await Secret.rotate(ctx.db);
    return null;
  },
});
