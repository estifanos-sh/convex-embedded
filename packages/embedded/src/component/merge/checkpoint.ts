import type { ClockSnapshot } from "../../merge/context";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { read as readTime } from "../time";
import { Cursor } from "./cursor";
import { clockDecode } from "./engine";

type Field = Doc<"fields">;
type Checkpoint = Doc<"checkpoints">;

/** The folded checkpoints of a field's epoch: the ready one a read stands on, and its blob. */
export class Checkpoints<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** The ready checkpoint furthest along the field's log, or `undefined` before the first fold. */
  async read(field: Field): Promise<Checkpoint | undefined> {
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_field_epoch_state_cursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("state", "ready"),
      )
      .order("desc")
      .take(1);
    return checkpoint;
  }

  /** The newest checkpoint of the field's epoch in any state, or `undefined`. */
  async latest(field: Field): Promise<Checkpoint | undefined> {
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .order("desc")
      .take(1);
    return checkpoint;
  }

  /** A ready checkpoint as the wire carries it; `undefined` while its blob is still staging. */
  manifest(checkpoint: Checkpoint) {
    if (checkpoint.bytes === undefined || checkpoint.hash === undefined) return undefined;
    return {
      id: checkpoint._id,
      epoch: checkpoint.epoch,
      bytes: checkpoint.bytes,
      hash: checkpoint.hash,
      ...(checkpoint.throughCursor === undefined
        ? {}
        : { throughCursor: Cursor.encode(checkpoint.throughCursor) }),
    };
  }

  /** The clock the checkpoint was folded with, or `undefined` for one that imports by replay. */
  clock(checkpoint: Checkpoint | undefined): ClockSnapshot | undefined {
    return checkpoint?.clock === undefined ? undefined : clockDecode(checkpoint.clock);
  }

  write(
    this: Checkpoints<MutationCtx>,
    field: Field,
    checkpoint: {
      throughCursor?: bigint;
      blobId: Id<"blobs">;
      bytes: number;
      hash: string;
      clock: ArrayBuffer;
    },
  ): Promise<Id<"checkpoints">> {
    const now = readTime();
    return this.ctx.db.insert("checkpoints", {
      fieldId: field._id,
      epoch: field.epoch,
      state: "ready",
      ...checkpoint,
      createdAt: now,
      updatedAt: now,
    });
  }

  /**
   * Delete a checkpoint and, when nothing else holds its blob, the blob's chunks up to `limit`
   * rows; `null` when a retained revision still references the checkpoint.
   */
  async remove(
    this: Checkpoints<MutationCtx>,
    checkpoint: Checkpoint,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean } | null> {
    const [reference] = await this.ctx.db
      .query("snapshots")
      .withIndex("by_checkpointid", (q) => q.eq("checkpointId", checkpoint._id))
      .take(1);
    if (reference) return null;
    const blobId = checkpoint.blobId;
    if (!blobId) {
      await this.ctx.db.delete("checkpoints", checkpoint._id);
      return { deleted: 1, isDone: true };
    }

    const [checkpoints, revisions] = await Promise.all([
      this.ctx.db
        .query("checkpoints")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(2),
      this.ctx.db
        .query("snapshots")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(1),
    ]);
    if (checkpoints.length > 1 || revisions.length > 0) {
      await this.ctx.db.delete("checkpoints", checkpoint._id);
      return { deleted: 1, isDone: true };
    }

    const blob = await this.ctx.db.get(blobId);
    let deleted = 0;
    if (blob) {
      await this.ctx.db.delete("blobs", blob._id);
      deleted = 1;
    }
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(limit - deleted + 1);
    const chunkPage = chunks.slice(0, limit - deleted);
    for (const chunk of chunkPage) await this.ctx.db.delete("chunks", chunk._id);
    deleted += chunkPage.length;
    if (chunks.length > chunkPage.length) return { deleted, isDone: false };
    if (deleted >= limit) return { deleted, isDone: false };
    await this.ctx.db.delete("checkpoints", checkpoint._id);
    return { deleted: deleted + 1, isDone: true };
  }
}
