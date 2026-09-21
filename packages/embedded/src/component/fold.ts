import { WIRE_BLOB_CHUNK_BYTES } from "../contract/generated";
import { bytesHash } from "../lib/hash";
import { MAX_SOURCE_CHECKPOINT_CHUNKS, MAX_SOURCE_EFFECTS } from "./bounds";
import { Checkpoints } from "./merge/checkpoint";
import { ClockSnapshot } from "./merge/engine";
import { Fields } from "./merge/field";
import type { Id, MutationCtx, QueryCtx } from "./server";
import { read as readTime } from "./time";

const MIN_FOLD_TAIL_EFFECTS = 4;

/**
 * Folding a field's tail into a checkpoint, off the push path.
 *
 * A push only appends; it schedules a fold when a group lands at a fold height. The fold reads the
 * base and the tail at one snapshot, folds them, and writes the checkpoint through a mutation
 * that reads nothing a push writes — so neither the fold nor the pushes around it wait on or
 * conflict with each other. A fold that finds the field already folded past what it read writes
 * nothing.
 */
export class Fold<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** Whether a tail has grown enough, relative to the base it stands on, to pay for a rewrite. */
  static due(
    this: void,
    base: { checkpointBytes: number; tail: number; tailBytes: number },
  ): boolean {
    if (base.tail < MIN_FOLD_TAIL_EFFECTS) return false;
    return base.tailBytes * base.tail >= 2 * base.checkpointBytes;
  }

  /** A snapshot cut into the chunks its blob stores, each with its digest. */
  static async chunks(snapshot: ArrayBuffer): Promise<Array<{ bytes: ArrayBuffer; hash: string }>> {
    const source = new Uint8Array(snapshot);
    const chunks: ArrayBuffer[] = [];
    for (let start = 0; start < source.byteLength; start += WIRE_BLOB_CHUNK_BYTES) {
      chunks.push(
        new Uint8Array(
          source.subarray(start, Math.min(start + WIRE_BLOB_CHUNK_BYTES, source.byteLength)),
        ).buffer,
      );
    }
    return await Promise.all(
      chunks.map(async (bytes) => ({ bytes, hash: await bytesHash(bytes) })),
    );
  }

  /** The field folded at one snapshot, or `null` when there is nothing due to fold. */
  async read(fieldId: Id<"fields">, epoch: number) {
    const field = await this.ctx.db.get("fields", fieldId);
    if (!field || field.detached || field.epoch !== epoch) return null;
    const checkpoint = await new Checkpoints(this.ctx).read(field);
    const folded = await new Fields(this.ctx).fold(
      field,
      { chunks: MAX_SOURCE_CHECKPOINT_CHUNKS, effects: MAX_SOURCE_EFFECTS },
      Fold.due,
    );
    if (
      folded.bytes === null ||
      folded.through === undefined ||
      folded.through === checkpoint?.throughCursor
    )
      return null;
    return {
      bytes: folded.bytes.buffer,
      clock: ClockSnapshot.encode(folded.engine.exportClock()),
      through: folded.through,
      supersedes: checkpoint?._id ?? null,
    };
  }

  /** Write the folded checkpoint over the one it read, unless another fold moved the field first. */
  async write(
    this: Fold<MutationCtx>,
    args: {
      fieldId: Id<"fields">;
      epoch: number;
      throughCursor: bigint;
      supersedes: Id<"checkpoints"> | null;
      hash: string;
      chunks: Array<{ bytes: ArrayBuffer; hash: string }>;
      clock: ArrayBuffer;
    },
  ): Promise<void> {
    const field = await this.ctx.db.get("fields", args.fieldId);
    if (!field || field.detached || field.epoch !== args.epoch) return;
    const checkpoints = new Checkpoints(this.ctx);
    const current = await checkpoints.read(field);
    if ((current?._id ?? null) !== args.supersedes) return;
    const bytes = args.chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0);
    const now = readTime();
    const prior = await this.ctx.db
      .query("blobs")
      .withIndex("by_hash", (q) => q.eq("hash", args.hash))
      .unique();
    let blobId = prior?._id;
    if (prior) {
      if (prior.bytes !== bytes || prior.chunks !== args.chunks.length) return;
    } else {
      blobId = await this.ctx.db.insert("blobs", {
        hash: args.hash,
        bytes,
        chunks: args.chunks.length,
        state: "ready",
        createdAt: now,
        updatedAt: now,
      });
      for (const [ordinal, chunk] of args.chunks.entries()) {
        await this.ctx.db.insert("chunks", {
          blobId,
          ordinal,
          bytes: chunk.bytes,
          hash: chunk.hash,
        });
      }
    }
    if (!blobId) return;
    const checkpointId = await checkpoints.write(field, {
      throughCursor: args.throughCursor,
      blobId,
      bytes,
      hash: args.hash,
      clock: args.clock,
    });
    if (current) {
      const superseded = current.blobId ? await this.ctx.db.get("blobs", current.blobId) : null;
      const removed = await checkpoints.remove(current, (superseded?.chunks ?? 0) + 2);
      if (!removed?.isDone) {
        await this.ctx.db.patch("checkpoints", checkpointId, { sourceCheckpointId: current._id });
      }
    }
  }
}
