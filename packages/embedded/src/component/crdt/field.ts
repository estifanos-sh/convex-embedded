import type { DataModelFromSchemaDefinition, GenericQueryCtx } from "convex/server";
import { v } from "convex/values";

import { crdtKindValidator } from "../model";
import schema from "../schema";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type QueryCtx = GenericQueryCtx<DataModel>;
type Field = DataModel["crdtFields"]["document"];

const compactionValidator = v.union(
  v.object({ state: v.literal("pending") }),
  v.object({ state: v.literal("complete"), bytes: v.number() }),
  v.object({ state: v.literal("failed"), failure: v.string() }),
);

export const crdtValueValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: crdtKindValidator,
  epoch: v.number(),
  detached: v.boolean(),
  compaction: v.optional(compactionValidator),
});

export async function crdtValue(ctx: QueryCtx, field: Field) {
  const [checkpoint] = await ctx.db
    .query("crdtCheckpoints")
    .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
      q.eq("fieldId", field._id).eq("epoch", field.epoch),
    )
    .order("desc")
    .take(1);
  const blob = checkpoint?.blobId ? await ctx.db.get("blobs", checkpoint.blobId) : null;
  return {
    table: field.table,
    rowId: field.rowId,
    field: field.field,
    kind: field.kind,
    epoch: field.epoch,
    detached: field.detached,
    compaction:
      checkpoint?.state === "requested"
        ? { state: "pending" as const }
        : checkpoint?.state === "ready" && blob
          ? { state: "complete" as const, bytes: blob.bytes }
          : checkpoint?.state === "failed"
            ? {
                state: "failed" as const,
                failure: checkpoint.failure ?? "CRDT compaction failed.",
              }
            : undefined,
  };
}
