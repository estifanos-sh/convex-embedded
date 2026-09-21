import { WIRE_BLOB_CHUNK_BYTES } from "../contract/generated";
import { bytesHash } from "../lib/hash";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { read as readTime } from "./time";

type Chunk = Doc<"chunks">;

/** Content-addressed byte blobs, stored as ordered chunks; a checkpoint or a snapshot names one. */
export class Blobs<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** The blob's chunks in order, or `undefined` when there are more than `bound`. */
  async chunks(blobId: Id<"blobs">, bound: number): Promise<Chunk[] | undefined> {
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(bound + 1);
    return chunks.length > bound ? undefined : chunks;
  }

  /** The chunks joined into one buffer; refused when an ordinal is missing. */
  static join(this: void, chunks: readonly { ordinal: number; bytes: ArrayBuffer }[]): ArrayBuffer {
    if (chunks.some((chunk, index) => chunk.ordinal !== index))
      throw new Error("merge checkpoint blob is incomplete.");
    const joined = new Uint8Array(
      chunks.reduce((bytes, chunk) => bytes + chunk.bytes.byteLength, 0),
    );
    let at = 0;
    for (const chunk of chunks) {
      joined.set(new Uint8Array(chunk.bytes), at);
      at += chunk.bytes.byteLength;
    }
    return joined.buffer;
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

  /** A blob's bytes, verified against its stored digest. */
  async read(blobId: Id<"blobs">): Promise<ArrayBuffer> {
    const blob = await this.ctx.db.get("blobs", blobId);
    if (!blob) throw new Error("Revision checkpoint blob is unavailable.");
    const chunks = (await this.chunks(blobId, blob.chunks)) ?? [];
    const bytes = Blobs.join(chunks);
    if (chunks.length !== blob.chunks || (await bytesHash(bytes)) !== blob.hash) {
      throw new Error("Revision checkpoint blob is corrupt.");
    }
    return bytes;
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

  /**
   * Release the blob `holder` references: nothing when another checkpoint or snapshot still
   * holds it, else the blob row and up to `limit` rows of its chunks; `isDone` once none remain.
   */
  async remove(
    this: Blobs<MutationCtx>,
    blobId: Id<"blobs">,
    holder: Id<"checkpoints"> | Id<"snapshots">,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const [checkpoints, snapshots] = await Promise.all([
      this.ctx.db
        .query("checkpoints")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(2),
      this.ctx.db
        .query("snapshots")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(2),
    ]);
    if ([...checkpoints, ...snapshots].some((row) => row._id !== holder)) {
      return { deleted: 0, isDone: true };
    }
    let deleted = 0;
    if (await this.ctx.db.get("blobs", blobId)) {
      await this.ctx.db.delete("blobs", blobId);
      deleted = 1;
    }
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(Math.max(0, limit - deleted) + 1);
    const page = chunks.slice(0, Math.max(0, limit - deleted));
    for (const chunk of page) await this.ctx.db.delete("chunks", chunk._id);
    return { deleted: deleted + page.length, isDone: chunks.length <= page.length };
  }
}
