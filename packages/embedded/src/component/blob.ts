import { WIRE_BLOB_CHUNK_BYTES } from "../contract/generated";
import { bytesHash } from "../lib/hash";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { read as readTime } from "./time";
import { hostedError } from "../lib/error";

type Chunk = Doc<"chunks">;

/** Content-addressed byte blobs, stored as ordered chunks; a checkpoint names its state image by one. */
export class Blobs<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** The blob's chunks in order, or `undefined` when there are more than `bound`. */
  async chunks(blobId: Id<"blobs">, bound: number): Promise<Chunk[] | undefined> {
    const blob = await this.ctx.db.get("blobs", blobId);
    if (blob === null) return [];
    if (blob.chunks > bound) return undefined;
    const chunks = await this.slice(blob, 0, blob.chunks);
    if (chunks.length !== blob.chunks)
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob is incomplete.");
    return chunks;
  }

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

  /** Bytes cut into the chunks a blob stores, each with its digest. */
  static async split(
    this: void,
    bytes: ArrayBuffer,
  ): Promise<Array<{ bytes: ArrayBuffer; hash: string }>> {
    const source = new Uint8Array(bytes);
    const chunks: ArrayBuffer[] = [];
    for (let start = 0; start < source.byteLength; start += WIRE_BLOB_CHUNK_BYTES) {
      chunks.push(source.slice(start, start + WIRE_BLOB_CHUNK_BYTES).buffer);
    }
    return await Promise.all(
      chunks.map(async (bytes) => ({ bytes, hash: await bytesHash(bytes) })),
    );
  }

  /** The blob with this digest, or a new one holding these chunks. `null` when it is held with other bytes. */
  async write(
    this: Blobs<MutationCtx>,
    chunks: readonly { bytes: ArrayBuffer; hash: string }[],
    hash: string,
  ): Promise<Id<"blobs"> | null> {
    const bytes = chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0);
    const existing = await this.ctx.db
      .query("blobs")
      .withIndex("by_hash", (q) => q.eq("hash", hash))
      .unique();
    if (existing) {
      return existing.bytes === bytes && existing.chunks === chunks.length ? existing._id : null;
    }
    const now = readTime();
    const blobId = await this.ctx.db.insert("blobs", {
      hash,
      bytes,
      chunks: chunks.length,
      createdAt: now,
      updatedAt: now,
    });
    for (const [ordinal, chunk] of chunks.entries()) {
      await this.ctx.db.insert("chunks", { blobId, ordinal, ...chunk });
    }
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
   * the blob row and up to `limit` rows of its chunks; `isDone` once none remain. The row goes first, so no digest lookup finds a blob whose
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
    const budget = Math.max(0, limit - deleted);
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(budget + 1);
    const page = chunks.slice(0, budget);
    for (const chunk of page) await this.ctx.db.delete("chunks", chunk._id);
    return { deleted: deleted + page.length, isDone: chunks.length <= page.length };
  }
}
