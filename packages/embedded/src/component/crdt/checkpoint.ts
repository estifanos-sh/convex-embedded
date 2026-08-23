import { v } from "convex/values";

import { internalMutation } from "../_generated/server";
import { read as readTime } from "../time";

export const request = internalMutation({
  args: { table: v.string(), rowId: v.string(), field: v.string() },
  returns: v.union(v.object({ checkpointId: v.string() }), v.null()),
  handler: async (ctx, args) => {
    const field = await ctx.db
      .query("crdtFields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("field", args.field),
      )
      .unique();
    if (!field) throw new Error("CRDT field not found.");
    if (field.detached) throw new Error("Detached CRDT state cannot be compacted.");
    const [requested] = await ctx.db
      .query("crdtCheckpoints")
      .withIndex("by_field_epoch_state_cursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("state", "requested"),
      )
      .take(1);
    if (requested) return { checkpointId: requested._id };

    const [latest] = await ctx.db
      .query("crdtPayloads")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .order("desc")
      .take(1);
    const throughCursor = latest?.appendCursor;
    const [source] = await ctx.db
      .query("crdtCheckpoints")
      .withIndex("by_field_epoch_state_cursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("state", "ready"),
      )
      .order("desc")
      .take(1);
    const prior = await ctx.db
      .query("crdtCheckpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("throughCursor", throughCursor),
      )
      .unique();
    if (prior) {
      if (prior.state === "ready") return null;
      if (prior.state !== "failed") return { checkpointId: prior._id };
      await ctx.db.patch("crdtCheckpoints", prior._id, {
        state: "requested",
        failure: undefined,
        updatedAt: readTime(),
      });
      return { checkpointId: prior._id };
    }

    const checkpointId = await ctx.db.insert("crdtCheckpoints", {
      fieldId: field._id,
      epoch: field.epoch,
      ...(source === undefined ? {} : { sourceCheckpointId: source._id }),
      ...(throughCursor === undefined ? {} : { throughCursor }),
      state: "requested",
      createdAt: readTime(),
      updatedAt: readTime(),
    });
    return { checkpointId };
  },
});
