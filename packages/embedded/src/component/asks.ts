import { v } from "convex/values";

import { slotAskValidator } from "../server/batch";
import { mutation } from "./server";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";

export const experimental_reuseContext = true;

/** {@link Unreturned} */
export const write = mutation({
  get args() {
    return {
      root: v.string(),
      identity: v.string(),
      written: v.array(slotAskValidator()),
      released: v.array(v.string()),
      sweep: v.optional(v.object({ tag: v.string(), rows: v.number() })),
    };
  },
  get returns() {
    return v.boolean();
  },
  handler: async (ctx, { root, identity, written, released, sweep }) => {
    const slotted = async (slot: string) =>
      await ctx.db
        .query("asks")
        .withIndex("by_slot", (q) => q.eq("slot", slot))
        .unique();
    for (const { slot, digest } of written) {
      const held = await slotted(slot);
      if (held === null) await ctx.db.insert("asks", { slot, root, identity, digest });
      else await ctx.db.patch("asks", held._id, { root, identity, digest });
    }
    for (const slot of released) {
      const held = await slotted(slot);
      if (held !== null && held.root === root) await ctx.db.delete("asks", held._id);
    }
    if (sweep === undefined) return false;
    const before = await ctx.db
      .query("asks")
      .withIndex("by_root_and_slot", (q) => q.eq("root", root).lt("slot", sweep.tag))
      .take(sweep.rows + 1);
    const after =
      before.length > sweep.rows
        ? []
        : await ctx.db
            .query("asks")
            .withIndex("by_root_and_slot", (q) => q.eq("root", root).gte("slot", `${sweep.tag}g`))
            .take(sweep.rows - before.length + 1);
    const stale = [...before, ...after];
    for (const { _id } of stale.slice(0, sweep.rows)) await ctx.db.delete("asks", _id);
    return stale.length <= sweep.rows;
  },
});
