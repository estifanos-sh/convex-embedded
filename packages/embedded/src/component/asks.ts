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
      sweep: v.optional(
        v.object({ tag: v.string(), rows: v.number(), past: v.optional(v.string()) }),
      ),
    };
  },
  get returns() {
    return v.union(
      v.object({ kind: v.literal("swept") }),
      v.object({ kind: v.literal("owed"), past: v.optional(v.string()) }),
    );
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
    if (sweep === undefined) return { kind: "owed" as const };
    const { tag, rows, past } = sweep;
    const above = `${tag}g`;
    const from = past === undefined || (past >= tag && past < above) ? undefined : past;
    const before =
      from !== undefined && from >= above
        ? []
        : await ctx.db
            .query("asks")
            .withIndex("by_root_and_slot", (q) =>
              (from === undefined ? q.eq("root", root) : q.eq("root", root).gt("slot", from)).lt(
                "slot",
                tag,
              ),
            )
            .take(rows + 1);
    const after =
      before.length > rows
        ? []
        : await ctx.db
            .query("asks")
            .withIndex("by_root_and_slot", (q) =>
              from !== undefined && from >= above
                ? q.eq("root", root).gt("slot", from)
                : q.eq("root", root).gte("slot", above),
            )
            .take(rows - before.length + 1);
    const stale = [...before, ...after];
    const deleted = stale.slice(0, rows);
    for (const { _id } of deleted) await ctx.db.delete("asks", _id);
    if (stale.length > rows) return { kind: "owed" as const, past: deleted.at(-1)?.slot };
    return from === undefined ? { kind: "swept" as const } : { kind: "owed" as const };
  },
});
