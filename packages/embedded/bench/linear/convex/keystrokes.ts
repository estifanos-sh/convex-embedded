import { ConvexError, v } from "convex/values";

import { Lineage } from "../../../src/component/sequenced/lineage";
import { replicated } from "./embedded";

// The proto harness (`bench/proto.ts`) driven through the product: each field is a `proto` row's
// text, and each keystroke one of these replicated mutations, pushed through `embedded:push` in its
// device's batch and followed through `embedded:pull`.

/**
 * A field the harness names: its row, created through the replicated wrapper so its text starts
 * at seq 0, and its `fieldRef`, which its devices name it by.
 */
export const create = replicated.mutation({
  args: { field: v.string() },
  handler: async (ctx, { field }) => {
    const id = await ctx.db.insert("proto", { name: field, body: "" });
    return { id, ref: Lineage.ref("proto", id, "body") };
  },
});

const keystrokeArgs = { id: v.id("proto"), pos: v.number(), remove: v.number(), text: v.string() };

/** One keystroke, written as the device wrote it: `remove` scalars at `pos` replaced by `text`. */
export const type = replicated.mutation({
  args: keystrokeArgs,
  handler: async (ctx, { id, pos, remove, text }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", id });
    const chars = Array.from(row.body);
    chars.splice(Math.min(pos, chars.length), remove, text);
    await ctx.db.patch(id, { body: chars.join("") });
    return null;
  },
});

/**
 * The keystroke as a handler that decides for itself: it writes `text` upper-cased, a value the
 * device did not author, so the deployment's compile differs from the record and the run's write
 * stands (Head, finding 4).
 */
export const shout = replicated.mutation({
  args: keystrokeArgs,
  handler: async (ctx, { id, pos, remove, text }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", id });
    const chars = Array.from(row.body);
    chars.splice(Math.min(pos, chars.length), remove, text.toUpperCase());
    await ctx.db.patch(id, { body: chars.join("") });
    return null;
  },
});

/** A keystroke whose handler refuses it: the record settles rejected, and nothing it wrote stays. */
export const fail = replicated.mutation({
  args: keystrokeArgs,
  handler: () => {
    throw new ConvexError({ refused: "fail" });
  },
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;
