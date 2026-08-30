import type {
  DataModelFromSchemaDefinition,
  GenericMutationCtx,
  GenericQueryCtx,
} from "convex/server";
import { v } from "convex/values";

import { deleteResult, publicCrdtKind, publicCrdtKindValidator } from "../model";
import schema from "../schema";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type QueryCtx = GenericQueryCtx<DataModel>;
type MutationCtx = GenericMutationCtx<DataModel>;
type Field = DataModel["crdtFields"]["document"];
type Checkpoint = DataModel["crdtCheckpoints"]["document"];

const compactionValidator = v.union(
  v.object({ state: v.literal("pending") }),
  v.object({ state: v.literal("complete"), bytes: v.number() }),
  v.object({ state: v.literal("failed"), failure: v.string() }),
);

export const crdtValueValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: publicCrdtKindValidator,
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
    kind: publicCrdtKind(field.kind),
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

export async function readyCheckpointRead(
  ctx: QueryCtx | MutationCtx,
  field: Field,
): Promise<Checkpoint | undefined> {
  const [checkpoint] = await ctx.db
    .query("crdtCheckpoints")
    .withIndex("by_field_epoch_state_cursor", (q) =>
      q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("state", "ready"),
    )
    .order("desc")
    .take(1);
  return checkpoint;
}

/** Returns null when a retained revision pins the checkpoint. */
export async function checkpointRemove(
  ctx: MutationCtx,
  checkpoint: Checkpoint,
  limit: number,
): Promise<{ deleted: number; isDone: boolean } | null> {
  const [reference] = await ctx.db
    .query("revisionCrdt")
    .withIndex("by_checkpointid", (q) => q.eq("checkpointId", checkpoint._id))
    .take(1);
  if (reference) return null;
  const blobId = checkpoint.blobId;
  if (!blobId) {
    await ctx.db.delete("crdtCheckpoints", checkpoint._id);
    return deleteResult(1, true);
  }

  // revisionStaging owns a blob for an in-flight capture exactly like a retained revision does.
  const [checkpoints, staged, revisions] = await Promise.all([
    ctx.db
      .query("crdtCheckpoints")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(2),
    ctx.db
      .query("revisionStaging")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(1),
    ctx.db
      .query("revisionCrdt")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(1),
  ]);
  if (checkpoints.length > 1 || staged.length > 0 || revisions.length > 0) {
    await ctx.db.delete("crdtCheckpoints", checkpoint._id);
    return deleteResult(1, true);
  }

  // The blob row goes before its first chunk: a paged removal must never commit a readable blob
  // whose bytes it has already released, and a hash lookup can no longer adopt this one.
  const blob = await ctx.db.get(blobId);
  let deleted = 0;
  if (blob) {
    await ctx.db.delete("blobs", blob._id);
    deleted = 1;
  }
  const chunks = await ctx.db
    .query("blobChunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
    .take(limit - deleted + 1);
  const chunkPage = chunks.slice(0, limit - deleted);
  for (const chunk of chunkPage) await ctx.db.delete("blobChunks", chunk._id);
  deleted += chunkPage.length;
  if (chunks.length > chunkPage.length) return deleteResult(deleted, false);
  if (deleted >= limit) return deleteResult(deleted, false);
  await ctx.db.delete("crdtCheckpoints", checkpoint._id);
  return deleteResult(deleted + 1, true);
}
