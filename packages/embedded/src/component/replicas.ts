import { v } from "convex/values";

import { Writer } from "../sequence/id";
import { Replicas } from "./sequenced/replicas";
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
 * {@link Retired}: the operator's retire of one replica, one fact: its admission row is marked and
 * its directory row deleted, so no member wants its device again; its own pushes stay its own.
 */
export const retire = internalMutation({
  args: { replica: v.string() },
  returns: v.null(),
  handler: async (ctx, { replica }) => {
    const writer = Writer.replica(replica).hex;
    const row = await Replicas.row(ctx.db, writer);
    if (row !== null) await ctx.db.patch("admissions", row._id, { retired: true });
    for (const listed of await ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect())
      await ctx.db.delete("directory", listed._id);
    return null;
  },
});
