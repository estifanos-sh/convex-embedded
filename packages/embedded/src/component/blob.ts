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

  /** A ready blob's bytes, verified against its stored digest. */
  async read(blobId: Id<"blobs">): Promise<ArrayBuffer> {
    const blob = await this.ctx.db.get("blobs", blobId);
    if (!blob || blob.state !== "ready")
      throw new Error("Revision checkpoint blob is unavailable.");
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(blob.chunks + 1);
    const out = new Uint8Array(blob.bytes);
    let offset = 0;
    for (const chunk of chunks) {
      out.set(new Uint8Array(chunk.bytes), offset);
      offset += chunk.bytes.byteLength;
    }
    if (chunks.length !== blob.chunks || (await bytesHash(out.buffer)) !== blob.hash)
      throw new Error("Revision checkpoint blob is corrupt.");
    return out.buffer;
  }

  /** A ready blob's digest. */
  async hash(blobId: Id<"blobs">): Promise<string> {
    const blob = await this.ctx.db.get("blobs", blobId);
    if (!blob || blob.state !== "ready") throw new Error("Revision blob is unavailable.");
    return blob.hash;
  }

  /** The ready blob with this digest, inserted as one chunk when it is not held yet. */
  async write(this: Blobs<MutationCtx>, bytes: ArrayBuffer, hash: string): Promise<Id<"blobs">> {
    const existing = await this.ctx.db
      .query("blobs")
      .withIndex("by_hash", (q) => q.eq("hash", hash))
      .unique();
    if (existing) {
      if (existing.state !== "ready") throw new Error("Revision blob is unavailable.");
      return existing._id;
    }
    const now = readTime();
    const blobId = await this.ctx.db.insert("blobs", {
      hash,
      bytes: bytes.byteLength,
      chunks: 1,
      state: "ready",
      createdAt: now,
      updatedAt: now,
    });
    await this.ctx.db.insert("chunks", { blobId, ordinal: 0, bytes, hash });
    return blobId;
  }
}
