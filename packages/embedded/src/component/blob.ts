import { WIRE_BLOB_CHUNK_BYTES } from "../contract/generated";
import { bytesHash } from "../lib/hash";
import { Sha256 } from "../lib/sha";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { read as readTime } from "./time";
import { hostedError } from "../lib/error";

type Chunk = Doc<"chunks">;

/** Content-addressed byte blobs, stored as ordered chunks; a checkpoint or a snapshot names one. */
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

  /**
   * The blob's chunks from ordinal `from` up to `to`, each read where it is stored: its own rows,
   * then its base's below what it shares, and so on down.
   */
  async slice(blob: Doc<"blobs">, from: number, to: number): Promise<Chunk[]> {
    const levels: Chunk[][] = [];
    let level: Doc<"blobs"> | null = blob;
    let top = Math.min(to, blob.chunks);
    while (level !== null && top > from) {
      const own = level.base === undefined ? 0 : (level.shared ?? 0);
      const low = Math.max(from, own);
      const id = level._id;
      if (top > low) {
        levels.push(
          await this.ctx.db
            .query("chunks")
            .withIndex("by_blobid_and_ordinal", (q) =>
              q.eq("blobId", id).gte("ordinal", low).lt("ordinal", top),
            )
            .collect(),
        );
      }
      top = Math.min(top, own);
      level =
        top > from && level.base !== undefined ? await this.ctx.db.get("blobs", level.base) : null;
    }
    return levels.reverse().flat();
  }

  /** `length` bytes of the blob from `offset`, read from only the chunks holding them, each checked. */
  async range(blobId: Id<"blobs">, offset: number, length: number): Promise<Uint8Array> {
    const from = Math.floor(offset / WIRE_BLOB_CHUNK_BYTES);
    const to = Math.ceil((offset + length) / WIRE_BLOB_CHUNK_BYTES);
    const blob = await this.ctx.db.get("blobs", blobId);
    const chunks = blob === null ? [] : await this.slice(blob, from, to);
    if (chunks.length !== to - from)
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob is incomplete.");
    for (const chunk of chunks) {
      if ((await bytesHash(chunk.bytes)) !== chunk.hash) {
        throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob does not match its digest.");
      }
    }
    const joined = new Uint8Array(
      Blobs.join(chunks.map((chunk, index) => ({ ordinal: index, bytes: chunk.bytes }))),
    );
    const start = offset - from * WIRE_BLOB_CHUNK_BYTES;
    return joined.subarray(start, start + length);
  }

  /** The chunks joined into one buffer; refused when an ordinal is missing. */
  static join(this: void, chunks: readonly { ordinal: number; bytes: ArrayBuffer }[]): ArrayBuffer {
    if (chunks.some((chunk, index) => chunk.ordinal !== index))
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob is incomplete.");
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
    if (!blob) throw hostedError("EMBEDDED_INVARIANT", "Revision checkpoint blob is unavailable.");
    const chunks = (await this.chunks(blobId, blob.chunks)) ?? [];
    const bytes = Blobs.join(chunks);
    if (chunks.length !== blob.chunks || (await bytesHash(bytes)) !== blob.hash) {
      throw hostedError("EMBEDDED_INVARIANT", "Revision checkpoint blob is corrupt.");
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
    const state = new Sha256();
    for (const chunk of chunks.slice(0, -1)) state.absorb(new Uint8Array(chunk.bytes));
    const now = readTime();
    const blobId = await this.ctx.db.insert("blobs", {
      hash,
      bytes,
      chunks: chunks.length,
      state: state.state.slice().buffer,
      createdAt: now,
      updatedAt: now,
    });
    for (const [ordinal, chunk] of chunks.entries()) {
      await this.ctx.db.insert("chunks", { blobId, ordinal, ...chunk });
    }
    return blobId;
  }

  /**
   * The chunks and digest of a blob's first `from` chunks followed by `rest`, resumed from
   * `state`, the SHA-256 state over those chunks; every chunk before the last is whole, so the
   * resumed digest never rereads them.
   */
  static async append(
    this: void,
    from: number,
    state: ArrayBuffer | undefined,
    rest: ArrayBuffer,
  ): Promise<{
    chunks: Array<{ bytes: ArrayBuffer; hash: string }>;
    hash: string;
    state: ArrayBuffer;
  }> {
    const chunks = await Blobs.split(rest);
    const digest = new Sha256(
      state === undefined ? undefined : new Uint8Array(state),
      from * WIRE_BLOB_CHUNK_BYTES,
    );
    for (const chunk of chunks.slice(0, -1)) digest.absorb(new Uint8Array(chunk.bytes));
    const resumed = digest.state.slice().buffer;
    const hash = Array.from(
      digest.finish(new Uint8Array(chunks.at(-1)?.bytes ?? new ArrayBuffer(0))),
      (byte) => byte.toString(16).padStart(2, "0"),
    ).join("");
    return { chunks, hash, state: resumed };
  }

  /**
   * The blob holding `base`'s first `from` chunks followed by `chunks`. `base` itself is rewritten
   * from `from` on when `holder` alone holds it, so a checkpoint growing by a fold rewrites its last
   * chunk rather than every chunk. A blob another holder keeps is shared: the new blob names it as
   * its base for the first `from` chunks, which are whole and never rewritten, and stores only
   * `chunks`. `null` when the digest names a blob holding other bytes.
   */
  async extend(
    this: Blobs<MutationCtx>,
    base: { blobId: Id<"blobs">; holder: Id<"checkpoints"> | null } | null,
    next: {
      from: number;
      chunks: readonly { bytes: ArrayBuffer; hash: string }[];
      hash: string;
      state: ArrayBuffer;
    },
  ): Promise<Id<"blobs"> | null> {
    const { from, chunks, hash, state } = next;
    const bytes =
      from * WIRE_BLOB_CHUNK_BYTES +
      chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0);
    const count = from + chunks.length;
    const existing = await this.ctx.db
      .query("blobs")
      .withIndex("by_hash", (q) => q.eq("hash", hash))
      .unique();
    if (existing) {
      return existing.bytes === bytes && existing.chunks === count ? existing._id : null;
    }
    // A blob another blob names as its base keeps only chunks below `from`, which stay whole, so
    // rewriting from `from` on leaves every blob standing on it as it was.
    if (
      base !== null &&
      base.holder !== null &&
      (await this.#holders(base.blobId)).every((id) => id === base.holder)
    ) {
      const stale = await this.ctx.db
        .query("chunks")
        .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", base.blobId).gte("ordinal", from))
        .collect();
      for (const chunk of stale) await this.ctx.db.delete("chunks", chunk._id);
      for (const [index, chunk] of chunks.entries()) {
        await this.ctx.db.insert("chunks", {
          blobId: base.blobId,
          ordinal: from + index,
          ...chunk,
        });
      }
      await this.ctx.db.patch("blobs", base.blobId, {
        hash,
        bytes,
        chunks: count,
        state,
        updatedAt: readTime(),
      });
      return base.blobId;
    }
    let home = base === null || from === 0 ? null : await this.ctx.db.get("blobs", base.blobId);
    if (from > 0 && (home === null || home.chunks < from)) {
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob is incomplete.");
    }
    while (home?.base !== undefined && (home.shared ?? 0) >= from) {
      home = await this.ctx.db.get("blobs", home.base);
    }
    const now = readTime();
    const blobId = await this.ctx.db.insert("blobs", {
      hash,
      bytes,
      chunks: count,
      state,
      ...(home === null ? {} : { base: home._id, shared: from }),
      createdAt: now,
      updatedAt: now,
    });
    for (const [index, chunk] of chunks.entries()) {
      await this.ctx.db.insert("chunks", {
        blobId,
        ordinal: from + index,
        bytes: chunk.bytes,
        hash: chunk.hash,
      });
    }
    return blobId;
  }

  /**
   * The checkpoints and snapshots naming a blob: as their history, their state image, or a
   * restored arena's pages.
   */
  async #holders(blobId: Id<"blobs">): Promise<Array<Id<"checkpoints"> | Id<"snapshots">>> {
    const [checkpoints, images, restored, snapshots] = await Promise.all([
      this.ctx.db
        .query("checkpoints")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(2),
      this.ctx.db
        .query("checkpoints")
        .withIndex("by_imageblobid", (q) => q.eq("imageBlobId", blobId))
        .take(2),
      this.ctx.db
        .query("checkpoints")
        .withIndex("by_restoredblobid", (q) => q.eq("restoredBlobId", blobId))
        .take(2),
      this.ctx.db
        .query("snapshots")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(2),
    ]);
    return [...checkpoints, ...images, ...restored, ...snapshots].map((row) => row._id);
  }

  /** Whether another blob names this one as its base, so its chunks below that share stay. */
  async based(blobId: Id<"blobs">): Promise<boolean> {
    const standing = await this.ctx.db
      .query("blobs")
      .withIndex("by_base", (q) => q.eq("base", blobId))
      .first();
    return standing !== null;
  }

  /**
   * Release the blob `holder` references: nothing when another checkpoint, snapshot or blob still
   * holds it, else the blob row, the base it stands on in turn, and up to `limit` rows of its
   * chunks; `isDone` once none remain. The row goes first, so no digest lookup finds a blob whose
   * chunks are going; chunks a release leaves behind are the orphan sweep's.
   */
  async remove(
    this: Blobs<MutationCtx>,
    blobId: Id<"blobs">,
    holder: Id<"checkpoints"> | Id<"snapshots"> | null,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    if ((await this.#holders(blobId)).some((id) => id !== holder) || (await this.based(blobId))) {
      return { deleted: 0, isDone: true };
    }
    let deleted = 0;
    let isDone = true;
    const blob = await this.ctx.db.get("blobs", blobId);
    if (blob !== null) {
      await this.ctx.db.delete("blobs", blobId);
      deleted = 1;
      if (blob.base !== undefined) {
        const released = await this.remove(blob.base, null, Math.max(0, limit - deleted));
        deleted += released.deleted;
        isDone = released.isDone;
      }
    }
    const budget = Math.max(0, limit - deleted);
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(budget + 1);
    const page = chunks.slice(0, budget);
    for (const chunk of page) await this.ctx.db.delete("chunks", chunk._id);
    return { deleted: deleted + page.length, isDone: isDone && chunks.length <= page.length };
  }
}
