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

/** docs/spec/sync/reset.md, Stamp; {@link Sealed} */
export const read = query({
  get args() {
    return {};
  },
  get returns() {
    return v.union(
      v.literal("current"),
      v.literal("reset"),
      v.literal("stalled"),
      v.literal("stale"),
      v.literal("unsealed"),
    );
  },
  handler: async (ctx) => {
    const standing = await new Stamp(ctx.db).read();
    if (standing === "current")
      return (await Secret.find(ctx.db)) === undefined ? "unsealed" : standing;
    return standing === "reset" && (await Stamp.stalled(ctx.db)) ? "stalled" : standing;
  },
});

/** {@link Epoch} */
export const epoch = query({
  get args() {
    return {};
  },
  get returns() {
    return v.union(v.object({ id: v.string(), first: v.boolean() }), v.null());
  },
  handler: async (ctx) => await new Stamp(ctx.db).epoch(),
});

/** {@link Denied} */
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

/** {@link Minted}, {@link Folded}; docs/spec/sync/reset.md, Begin */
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

/** {@link Ids} */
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

/** {@link Minted}, {@link Epoch} */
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
