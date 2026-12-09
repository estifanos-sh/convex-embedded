import { v } from "convex/values";

import { handlesValidator } from "./handles";
import { Reset } from "./reset";
import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { internalMutation, mutation, query } from "./server";
import type { Rotated } from "../../../../docs/spec/sync/drift.yaml";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Denied, Epoch, Folded, Ids, Minted } from "../../../../docs/spec/sync/reset.md";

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
 * identity read answers `resetting` calls it, and waits for that read to answer again. `handles`, the
 * application's mutations the reset schedules: its step minting the rows again once the state is
 * cleared ({@link Minted}), and the settles a slice waiting on a field's fold schedules
 * ({@link Folded}).
 */
export const reset = mutation({
  get args() {
    return { handles: v.optional(handlesValidator()) };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { handles }) => {
    await Stamp.begin(ctx, handles);
    return null;
  },
});

/** {@link Ids}: where the application's step `slice` mints its rows again from, the index it
 * mints under; `null` for a step no longer named, or no reset waiting on one. */
export const reminting = query({
  get args() {
    return { slice: v.number() };
  },
  get returns() {
    return v.union(
      v.null(),
      v.object({
        index: v.number(),
        table: v.string(),
        after: v.number(),
        id: v.optional(v.string()),
      }),
    );
  },
  handler: async (ctx, { slice }) => {
    const resume = await Stamp.reminting(ctx.db, slice);
    if (resume === undefined) return null;
    return {
      index: resume.index ?? 0,
      table: resume.table,
      after: resume.after,
      ...(resume.id === undefined ? {} : { id: resume.id }),
    };
  },
});

/**
 * {@link Minted}: the application's step `slice` minted its rows again up to the row `id` of
 * `table` created at `after`, and the next step goes on past it; with no `table`, every row, which
 * ends the reset ({@link Epoch}). Nothing for a step no longer named.
 */
export const reminted = mutation({
  get args() {
    return {
      slice: v.number(),
      table: v.optional(v.string()),
      after: v.number(),
      id: v.optional(v.string()),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { slice, table, after, id }) => {
    const row = await Stamp.row(ctx.db);
    const resume = await Stamp.reminting(ctx.db, slice);
    if (row === null || resume === undefined) return null;
    if (table === undefined) await Stamp.ended(ctx, row._id);
    else
      await Stamp.start(ctx, {
        kind: "remint",
        table,
        after,
        ...(resume.index === undefined ? {} : { index: resume.index }),
        ...(id === undefined ? {} : { id }),
      });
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
