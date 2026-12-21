import { v } from "convex/values";

import { ReplicaName } from "./replicaname";
import { Reference } from "../lib/reference";
import type { internal } from "./_generated/api";
import { Retirement } from "./retirement";
import { internalMutation } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Superseded } from "../../../../docs/spec/sync/peers.yaml";

export const experimental_reuseContext = true;

/** docs/spec/sync/retention.yaml, Retired */
const RELEASE = Reference.encode<typeof internal.steps.release>("steps:release");

/** {@link Retired}, {@link Superseded}; docs/spec/sync/retention.yaml, Silent */
export const retire = internalMutation({
  get args() {
    return { replica: v.string() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { replica }) => {
    const writer = ReplicaName.held(replica).writer.hex;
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
    if (await new Retirement(ctx).step(writer, replica))
      await ctx.scheduler.runAfter(0, RELEASE, { writer, replica });
    return null;
  },
});
