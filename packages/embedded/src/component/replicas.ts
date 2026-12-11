import { v } from "convex/values";

import { Writer } from "../sequence/id";
import { Room } from "./room";
import { internalMutation } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Superseded } from "../../../../docs/spec/sync/peers.yaml";

export const experimental_reuseContext = true;

/**
 * {@link Retired}: the operator's retire of one replica, one fact: a `retired` row of its writer
 * and of each key its directory rows named, which replace them, so neither the replica nor that key
 * lists again and no member wants its device again; its own pushes stay its own. Every claim of a
 * record of its writer goes with it ({@link Superseded}).
 */
export const retire = internalMutation({
  get args() {
    return { replica: v.string() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { replica }) => {
    const writer = Writer.replica(replica).hex;
    const listed = await ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect();
    for (const { _id, key } of listed) {
      await ctx.db.delete("directory", _id);
      for (const published of await ctx.db
        .query("published")
        .withIndex("by_key", (q) => q.eq("key", key))
        .collect())
        await ctx.db.delete("published", published._id);
      await ctx.db.insert("retired", { writer, key });
    }
    if (
      listed.length === 0 &&
      (await ctx.db
        .query("retired")
        .withIndex("by_writer", (q) => q.eq("writer", writer))
        .first()) === null
    )
      await ctx.db.insert("retired", { writer });
    await new Room(ctx).release(writer);
    return null;
  },
});
