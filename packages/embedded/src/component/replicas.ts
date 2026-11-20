import { v } from "convex/values";

import { Writer } from "../sequence/id";
import { internalMutation } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";

/** A replica's id as every request names it: 32 lowercase hex digits, never all zero. */
export class ReplicaId {
  static decode(this: void, input: string): string | undefined {
    return /^[0-9a-f]{32}$/.test(input) && input !== "00000000000000000000000000000000"
      ? input
      : undefined;
  }
}

/**
 * {@link Retired}: the operator's retire of one replica, one fact: a `retired` row of its writer
 * and of each key its directory rows named, which replace them, so neither the replica nor that key
 * lists again and no member wants its device again; its own pushes stay its own.
 */
export const retire = internalMutation({
  args: { replica: v.string() },
  returns: v.null(),
  handler: async (ctx, { replica }) => {
    const writer = Writer.replica(replica).hex;
    const listed = await ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect();
    for (const { _id, key } of listed) {
      await ctx.db.delete("directory", _id);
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
    return null;
  },
});
