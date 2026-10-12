import { WIRE_BLOB_CHUNK_BYTES } from "../contract/generated";
import { bytesHash } from "../lib/hash";
import { Domain } from "../lib/domain";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { read as readTime } from "./time";

/** Chunks one transaction reads and deletes: half of Convex's 16 MiB data read. */
export const CHUNK_SLICE = Math.floor((8 * 1024 * 1024) / WIRE_BLOB_CHUNK_BYTES);

type Chunk = Doc<"chunks">;

/** Content-addressed byte blobs, stored as ordered chunks; a checkpoint names its state image by one. */
export class Blobs<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** The blob's chunks from ordinal `from` up to `to`. */
  async slice(blob: Doc<"blobs">, from: number, to: number): Promise<Chunk[]> {
    const top = Math.min(to, blob.chunks);
    if (top <= from) return [];
    return await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) =>
        q.eq("blobId", blob._id).gte("ordinal", from).lt("ordinal", top),
      )
      .collect();
  }

  /** A new blob holding nothing yet, to append chunks to and then {@link seal}. */
  async create(this: Blobs<MutationCtx>): Promise<Id<"blobs">> {
    const now = readTime();
    return await this.ctx.db.insert("blobs", {
      hash: new ArrayBuffer(0),
      bytes: 0,
      chunks: 0,
      createdAt: now,
      updatedAt: now,
    });
  }

  /** Append the chunk at `ordinal` to a blob being written. */
  async write(
    this: Blobs<MutationCtx>,
    blobId: Id<"blobs">,
    ordinal: number,
    bytes: ArrayBuffer,
  ): Promise<void> {
    await this.ctx.db.insert("chunks", {
      blobId,
      ordinal,
      bytes,
      hash: bytesHash(Domain.IMAGE, bytes),
    });
  }

  /**
   * Name a written blob by the digest of its bytes: the blob that holds them, which is another
   * blob when one holds that digest already, or `null` when that one holds other bytes.
   */
  async seal(
    this: Blobs<MutationCtx>,
    blobId: Id<"blobs">,
    sealed: { hash: ArrayBuffer; bytes: number; chunks: number },
  ): Promise<Id<"blobs"> | null> {
    const existing = await this.ctx.db
      .query("blobs")
      .withIndex("by_hash", (q) => q.eq("hash", sealed.hash))
      .first();
    if (existing !== null && existing._id !== blobId) {
      return existing.bytes === sealed.bytes && existing.chunks === sealed.chunks
        ? existing._id
        : null;
    }
    await this.ctx.db.patch("blobs", blobId, { ...sealed, updatedAt: readTime() });
    return blobId;
  }

  /** The checkpoints naming a blob as their state image. */
  async #holders(blobId: Id<"blobs">): Promise<Array<Id<"checkpoints">>> {
    const images = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_imageblobid", (q) => q.eq("imageBlobId", blobId))
      .take(2);
    return images.map((row) => row._id);
  }

  /**
   * Release the blob `holder` references: nothing when another checkpoint still holds it, else
   * the blob row and up to `limit` rows of its chunks, never more than {@link CHUNK_SLICE}; `isDone` once none remain. The row goes first, so no digest lookup finds a blob whose
   * chunks are going; chunks a release leaves behind are the orphan sweep's.
   */
  async remove(
    this: Blobs<MutationCtx>,
    blobId: Id<"blobs">,
    holder: Id<"checkpoints"> | null,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    if ((await this.#holders(blobId)).some((id) => id !== holder)) {
      return { deleted: 0, isDone: true };
    }
    let deleted = 0;
    if ((await this.ctx.db.get("blobs", blobId)) !== null) {
      await this.ctx.db.delete("blobs", blobId);
      deleted = 1;
    }
    const budget = Math.min(CHUNK_SLICE, Math.max(0, limit - deleted));
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(budget + 1);
    const page = chunks.slice(0, budget);
    for (const chunk of page) await this.ctx.db.delete("chunks", chunk._id);
    return { deleted: deleted + page.length, isDone: chunks.length <= page.length };
  }
}
