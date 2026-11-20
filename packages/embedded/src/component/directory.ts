import { v } from "convex/values";

import { peerRefused } from "../lib/error";
import { Writer } from "../sequence/id";
import { Replicas } from "./sequenced/replicas";
import { mutation, query } from "./server";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";

/** A row as its principal's devices read it ({@link Members}). */
export const listedValidator = v.object({ key: v.string(), relay: v.optional(v.string()) });

/**
 * {@link Members}: the row of the device key `key`, which the caller proved it holds under its live
 * token as `principal`; one row a device, so the replica's row under an earlier key goes, and a
 * row that already says this writes nothing. A replica retired, a key one listed, or a replica
 * bound to another principal holds none ({@link Retired}).
 */
export const write = mutation({
  args: {
    principal: v.string(),
    key: v.string(),
    relay: v.optional(v.string()),
    replica: v.string(),
  },
  returns: v.null(),
  handler: async (ctx, { principal, key, relay, replica }) => {
    const writer = Writer.replica(replica).hex;
    const retiredWriter = await ctx.db
      .query("retired")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .first();
    const retiredKey = await ctx.db
      .query("retired")
      .withIndex("by_key", (q) => q.eq("key", key))
      .first();
    if (retiredWriter !== null || retiredKey !== null)
      throw peerRefused("A retired replica, or a key one listed, holds no directory row.");
    const admission = await Replicas.row(ctx.db, writer);
    if (admission !== null && admission.identity !== principal)
      throw peerRefused("A directory row names a replica of another principal.");
    for (const earlier of await ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect())
      if (earlier.key !== key) await ctx.db.delete("directory", earlier._id);
    const held = await ctx.db
      .query("directory")
      .withIndex("by_key", (q) => q.eq("key", key))
      .unique();
    const row = { key, principal, relay, writer };
    if (held === null) await ctx.db.insert("directory", row);
    else if (held.principal !== principal || held.relay !== relay || held.writer !== writer)
      await ctx.db.replace("directory", held._id, row);
    return null;
  },
});

/** {@link Members}: the rows of `principal`'s devices, and no other principal's. */
export const read = query({
  args: { principal: v.string() },
  returns: v.array(listedValidator),
  handler: async (ctx, { principal }) =>
    (
      await ctx.db
        .query("directory")
        .withIndex("by_principal", (q) => q.eq("principal", principal))
        .collect()
    ).map(({ key, relay }) => (relay === undefined ? { key } : { key, relay })),
});
