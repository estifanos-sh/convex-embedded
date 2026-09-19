import type {
  DataModelFromSchemaDefinition,
  GenericMutationCtx,
  GenericQueryCtx,
} from "convex/server";
import { v } from "convex/values";

import { deleteResult, publicMergeKind, publicMergeKindValidator } from "../model";
import schema from "../schema";
import { WIRE_CHECKPOINT_MAX_BYTES } from "../../contract/generated";
import { clockDecode, FieldEngine } from "./engine";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type QueryCtx = GenericQueryCtx<DataModel>;
type MutationCtx = GenericMutationCtx<DataModel>;
type Field = DataModel["fields"]["document"];
type Checkpoint = DataModel["checkpoints"]["document"];

const compactionValidator = v.union(
  v.object({ state: v.literal("pending") }),
  v.object({ state: v.literal("complete"), bytes: v.number() }),
  v.object({ state: v.literal("failed"), failure: v.string() }),
);

export const mergeValueValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: publicMergeKindValidator,
  epoch: v.number(),
  detached: v.boolean(),
  compaction: v.optional(compactionValidator),
});

export async function mergeValue(ctx: QueryCtx, field: Field) {
  const [checkpoint] = await ctx.db
    .query("checkpoints")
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
    kind: publicMergeKind(field.kind),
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
                failure: checkpoint.failure ?? "merge compaction failed.",
              }
            : undefined,
  };
}

/**
 * The field's current state folded into one snapshot: its ready checkpoint restored with the
 * clock it was folded with, and every effect applied since. Reads the tail, so it belongs to
 * paths that need the whole value at once — a revision, a fold — not to a push. `due` is
 * consulted once the tail is known and before any bytes are imported: a fold that is not due
 * costs its reads alone, with `bytes` null and the engine empty.
 */
export async function fieldStateFold(
  ctx: QueryCtx | MutationCtx,
  field: Field,
  bounds: { chunks: number; effects: number },
  due?: (base: { checkpointBytes: number; tail: number; tailBytes: number }) => boolean,
): Promise<{
  engine: FieldEngine;
  bytes: Uint8Array<ArrayBuffer> | null;
  through: bigint | undefined;
  tail: number;
  tailBytes: number;
}> {
  const checkpoint = await readyCheckpointRead(ctx, field);
  const tail = await ctx.db
    .query("effects")
    .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
      checkpoint?.throughCursor === undefined
        ? q.eq("fieldId", field._id).eq("epoch", field.epoch)
        : q
            .eq("fieldId", field._id)
            .eq("epoch", field.epoch)
            .gt("appendCursor", checkpoint.throughCursor),
    )
    .take(bounds.effects + 1);
  if (tail.length > bounds.effects) throw new Error("merge field tail exceeds its bounded source.");
  const applied: Array<{ bytes: ArrayBuffer; appendCursor: bigint }> = [];
  let tailBytes = 0;
  for (const effect of tail) {
    if (effect.state !== "applied" || typeof effect.appendCursor !== "bigint")
      throw new Error("merge causal log contains an uncommitted effect.");
    applied.push({ bytes: effect.bytes, appendCursor: effect.appendCursor });
    tailBytes += effect.bytes.byteLength;
  }
  const engine = new FieldEngine();
  if (
    due !== undefined &&
    !due({ checkpointBytes: checkpoint?.bytes ?? 0, tail: tail.length, tailBytes })
  ) {
    return { engine, bytes: null, through: undefined, tail: tail.length, tailBytes };
  }
  if (checkpoint?.blobId) {
    const chunks = await ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", checkpoint.blobId!))
      .take(bounds.chunks + 1);
    if (chunks.length > bounds.chunks)
      throw new Error("merge field checkpoint exceeds its bounded source.");
    if (chunks.some((chunk, index) => chunk.ordinal !== index))
      throw new Error("merge checkpoint blob is incomplete.");
    const total = chunks.reduce((bytes, chunk) => bytes + chunk.bytes.byteLength, 0);
    const joined = new Uint8Array(total);
    let at = 0;
    for (const chunk of chunks) {
      joined.set(new Uint8Array(chunk.bytes), at);
      at += chunk.bytes.byteLength;
    }
    engine.importCheckpoint(
      joined.buffer,
      checkpoint.clock === undefined ? undefined : clockDecode(checkpoint.clock),
    );
  }
  let through = checkpoint?.throughCursor;
  for (const effect of applied) {
    engine.import(effect.bytes);
    through = effect.appendCursor;
  }
  return {
    engine,
    bytes: engine.snapshot(WIRE_CHECKPOINT_MAX_BYTES),
    through,
    tail: tail.length,
    tailBytes,
  };
}

export async function readyCheckpointRead(
  ctx: QueryCtx | MutationCtx,
  field: Field,
): Promise<Checkpoint | undefined> {
  const [checkpoint] = await ctx.db
    .query("checkpoints")
    .withIndex("by_field_epoch_state_cursor", (q) =>
      q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("state", "ready"),
    )
    .order("desc")
    .take(1);
  return checkpoint;
}

export async function checkpointRemove(
  ctx: MutationCtx,
  checkpoint: Checkpoint,
  limit: number,
): Promise<{ deleted: number; isDone: boolean } | null> {
  const [reference] = await ctx.db
    .query("snapshots")
    .withIndex("by_checkpointid", (q) => q.eq("checkpointId", checkpoint._id))
    .take(1);
  if (reference) return null;
  const blobId = checkpoint.blobId;
  if (!blobId) {
    await ctx.db.delete("checkpoints", checkpoint._id);
    return deleteResult(1, true);
  }

  const [checkpoints, revisions] = await Promise.all([
    ctx.db
      .query("checkpoints")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(2),
    ctx.db
      .query("snapshots")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(1),
  ]);
  if (checkpoints.length > 1 || revisions.length > 0) {
    await ctx.db.delete("checkpoints", checkpoint._id);
    return deleteResult(1, true);
  }

  const blob = await ctx.db.get(blobId);
  let deleted = 0;
  if (blob) {
    await ctx.db.delete("blobs", blob._id);
    deleted = 1;
  }
  const chunks = await ctx.db
    .query("chunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
    .take(limit - deleted + 1);
  const chunkPage = chunks.slice(0, limit - deleted);
  for (const chunk of chunkPage) await ctx.db.delete("chunks", chunk._id);
  deleted += chunkPage.length;
  if (chunks.length > chunkPage.length) return deleteResult(deleted, false);
  if (deleted >= limit) return deleteResult(deleted, false);
  await ctx.db.delete("checkpoints", checkpoint._id);
  return deleteResult(deleted + 1, true);
}
