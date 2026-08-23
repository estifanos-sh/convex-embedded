import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import { instantiateCompact } from "./compact";
import { internalAction, internalMutation, internalQuery } from "../_generated/server";
import { bytesHash } from "../../hash";
import { read as readTime } from "../time";
import { WIRE_BLOB_CHUNK_BYTES } from "../../contract/generated";

const PAGE_BYTES = 8 * 1024 * 1024;
const EFFECTS_PER_PAGE = 8;
const CHUNKS_PER_PAGE = Math.floor(PAGE_BYTES / WIRE_BLOB_CHUNK_BYTES);
const MAX_BLOB_CHUNKS = 32_000;
const MAX_SNAPSHOT_BYTES = 8 * 1024 * 1024;
const sourceRead = makeFunctionReference<"query">("crdt/compaction:source");
const blobWriteRef = makeFunctionReference<"mutation">("crdt/compaction:blobWrite");
const chunkWriteRef = makeFunctionReference<"mutation">("crdt/compaction:chunkWrite");
const publishRef = makeFunctionReference<"mutation">("crdt/compaction:publish");
const failRef = makeFunctionReference<"mutation">("crdt/compaction:fail");

export const source = internalQuery({
  args: {
    checkpointId: v.id("crdtCheckpoints"),
    phase: v.union(v.literal("chunks"), v.literal("effects")),
    cursor: v.union(v.string(), v.null()),
  },
  returns: v.union(
    v.object({ kind: v.literal("complete") }),
    v.object({ kind: v.literal("failed"), failure: v.string() }),
    v.object({
      kind: v.literal("ready"),
      chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.string() })),
      effects: v.array(v.object({ bytes: v.bytes(), hash: v.string() })),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
    }),
  ),
  handler: async (ctx, args) => {
    const checkpoint = await ctx.db.get("crdtCheckpoints", args.checkpointId);
    if (!checkpoint)
      return { kind: "failed" as const, failure: "CRDT compaction request is missing." };
    if (checkpoint.state === "ready") return { kind: "complete" as const };
    if (checkpoint.state === "failed")
      return { kind: "failed" as const, failure: checkpoint.failure ?? "CRDT compaction failed." };
    const field = await ctx.db.get("crdtFields", checkpoint.fieldId);
    if (!field || field.detached || field.epoch !== checkpoint.epoch)
      return { kind: "failed" as const, failure: "CRDT compaction source is stale." };
    const base = checkpoint.sourceCheckpointId
      ? await ctx.db.get("crdtCheckpoints", checkpoint.sourceCheckpointId)
      : null;
    if (
      base &&
      (base.state !== "ready" ||
        base.fieldId !== field._id ||
        base.epoch !== field.epoch ||
        !base.blobId)
    )
      return { kind: "failed" as const, failure: "CRDT compaction base checkpoint is stale." };
    if (args.phase === "chunks") {
      if (!base?.blobId) return ready([], [], null, true);
      const blob = await ctx.db.get("blobs", base.blobId);
      if (!blob || blob.state !== "ready")
        return { kind: "failed" as const, failure: "CRDT compaction base blob is unavailable." };
      const ordinal = args.cursor === null ? 0 : Number(args.cursor);
      if (!Number.isSafeInteger(ordinal) || ordinal < 0)
        return { kind: "failed" as const, failure: "CRDT compaction chunk cursor is invalid." };
      const page = await ctx.db
        .query("blobChunks")
        .withIndex("by_blobid_and_ordinal", (q) =>
          ordinal === 0
            ? q.eq("blobId", blob._id)
            : q.eq("blobId", blob._id).gt("ordinal", ordinal - 1),
        )
        .take(CHUNKS_PER_PAGE + 1);
      const chunks = page.slice(0, CHUNKS_PER_PAGE);
      if (chunks.some((chunk, index) => chunk.ordinal !== ordinal + index))
        return {
          kind: "failed" as const,
          failure: "CRDT compaction base checkpoint is incomplete.",
        };
      return ready(
        chunks.map(({ ordinal, bytes, hash }) => ({ ordinal, bytes, hash })),
        [],
        page.length > chunks.length ? String(ordinal + chunks.length) : null,
        page.length <= chunks.length,
      );
    }
    const range = ctx.db
      .query("crdtPayloads")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
        const floor = args.cursor ?? base?.throughCursor;
        if (checkpoint.throughCursor === undefined) {
          return floor === undefined
            ? q.eq("fieldId", field._id).eq("epoch", field.epoch)
            : q.eq("fieldId", field._id).eq("epoch", field.epoch).gt("appendCursor", floor);
        }
        return floor === undefined
          ? q
              .eq("fieldId", field._id)
              .eq("epoch", field.epoch)
              .lte("appendCursor", checkpoint.throughCursor)
          : q
              .eq("fieldId", field._id)
              .eq("epoch", field.epoch)
              .gt("appendCursor", floor)
              .lte("appendCursor", checkpoint.throughCursor);
      });
    const page = await range.order("asc").take(EFFECTS_PER_PAGE + 1);
    const effects = page.slice(0, EFFECTS_PER_PAGE);
    if (effects.some((effect) => effect.state !== "applied" || effect.appendCursor === undefined))
      return {
        kind: "failed" as const,
        failure: "CRDT compaction source contains an uncommitted effect.",
      };
    if (effects.reduce((total, effect) => total + effect.bytes.byteLength, 0) > PAGE_BYTES)
      return {
        kind: "failed" as const,
        failure: "CRDT compaction effect page exceeds transport bounds.",
      };
    const last = effects.at(-1);
    return ready(
      [],
      effects.map(({ bytes, hash }) => ({ bytes, hash })),
      page.length > effects.length && last?.appendCursor ? last.appendCursor : null,
      page.length <= effects.length,
    );
  },
});

export const run = internalAction({
  args: { checkpointId: v.id("crdtCheckpoints") },
  returns: v.null(),
  handler: async (ctx, args) => {
    try {
      let compactor: Compactor | undefined;
      for (const phase of ["chunks", "effects"] as const) {
        let cursor: string | null = null;
        for (;;) {
          const page = (await ctx.runQuery(sourceRead, { ...args, phase, cursor })) as SourcePage;
          if (page.kind === "complete") return null;
          if (page.kind === "failed") throw new Error(page.failure);
          for (const value of phase === "chunks" ? page.chunks : page.effects) {
            if ((await bytesHash(value.bytes)) !== value.hash)
              throw new Error("CRDT compaction source hash changed.");
            (compactor ??= new Compactor()).import(value.bytes);
          }
          if (page.isDone) break;
          cursor = page.continueCursor;
        }
      }
      const snapshot = (compactor ?? new Compactor()).snapshot(MAX_SNAPSHOT_BYTES);
      const hash = await bytesHash(snapshot);
      const manifest = (await ctx.runMutation(blobWriteRef, {
        checkpointId: args.checkpointId,
        hash,
        bytes: snapshot.byteLength,
      })) as { ready: boolean; chunks: number };
      if (!manifest.ready)
        for (let ordinal = 0; ordinal < manifest.chunks; ordinal += 1) {
          const start = ordinal * WIRE_BLOB_CHUNK_BYTES;
          const chunk = new Uint8Array(
            snapshot.subarray(start, Math.min(start + WIRE_BLOB_CHUNK_BYTES, snapshot.byteLength)),
          ).buffer;
          await ctx.runMutation(chunkWriteRef, {
            checkpointId: args.checkpointId,
            hash,
            bytes: snapshot.byteLength,
            ordinal,
            chunk,
            chunkHash: await bytesHash(chunk),
          });
        }
      if (
        !(await ctx.runMutation(publishRef, {
          checkpointId: args.checkpointId,
          hash,
          bytes: snapshot.byteLength,
        }))
      )
        throw new Error("CRDT compaction request became stale.");
      return null;
    } catch (error) {
      const failure = error instanceof Error ? error.message : String(error);
      await ctx.runMutation(failRef, {
        checkpointId: args.checkpointId,
        failure: failure.slice(0, 1024),
      });
      throw error;
    }
  },
});

export const blobWrite = internalMutation({
  args: { checkpointId: v.id("crdtCheckpoints"), hash: v.string(), bytes: v.number() },
  returns: v.object({ ready: v.boolean(), chunks: v.number() }),
  handler: async (ctx, args) => {
    const checkpoint = await requested(ctx, args.checkpointId);
    if (!checkpoint) return { ready: true, chunks: 0 };
    const chunks = Math.ceil(args.bytes / WIRE_BLOB_CHUNK_BYTES);
    if (args.bytes < 1 || chunks < 1 || chunks > MAX_BLOB_CHUNKS)
      throw new Error("CRDT checkpoint exceeds Convex storage bounds.");
    const prior = await ctx.db
      .query("blobs")
      .withIndex("by_hash", (q) => q.eq("hash", args.hash))
      .unique();
    if (prior) {
      if (prior.bytes !== args.bytes || prior.chunks !== chunks)
        throw new Error("CRDT checkpoint blob hash conflicts.");
      await ctx.db.patch("crdtCheckpoints", checkpoint._id, {
        blobId: prior._id,
        updatedAt: readTime(),
      });
      return { ready: prior.state === "ready", chunks };
    }
    const now = readTime();
    const blobId = await ctx.db.insert("blobs", {
      hash: args.hash,
      bytes: args.bytes,
      chunks,
      state: "staging",
      createdAt: now,
      updatedAt: now,
    });
    await ctx.db.patch("crdtCheckpoints", checkpoint._id, { blobId, updatedAt: now });
    return { ready: false, chunks };
  },
});

export const chunkWrite = internalMutation({
  args: {
    checkpointId: v.id("crdtCheckpoints"),
    hash: v.string(),
    bytes: v.number(),
    ordinal: v.number(),
    chunk: v.bytes(),
    chunkHash: v.string(),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    const checkpoint = await requested(ctx, args.checkpointId);
    if (!checkpoint) return null;
    const blob = checkpoint.blobId ? await ctx.db.get("blobs", checkpoint.blobId) : null;
    if (
      !blob ||
      blob.hash !== args.hash ||
      blob.bytes !== args.bytes ||
      args.ordinal < 0 ||
      args.ordinal >= blob.chunks ||
      args.chunkHash !== (await bytesHash(args.chunk))
    )
      throw new Error("CRDT checkpoint chunk is invalid.");
    const prior = await ctx.db
      .query("blobChunks")
      .withIndex("by_blobid_and_ordinal", (q) =>
        q.eq("blobId", blob._id).eq("ordinal", args.ordinal),
      )
      .unique();
    if (!prior)
      await ctx.db.insert("blobChunks", {
        blobId: blob._id,
        ordinal: args.ordinal,
        bytes: args.chunk,
        hash: args.chunkHash,
      });
    else if (prior.hash !== args.chunkHash || !bytesEqual(prior.bytes, args.chunk))
      throw new Error("CRDT checkpoint chunk changed.");
    return null;
  },
});

export const publish = internalMutation({
  args: { checkpointId: v.id("crdtCheckpoints"), hash: v.string(), bytes: v.number() },
  returns: v.boolean(),
  handler: async (ctx, args) => {
    const checkpoint = await requested(ctx, args.checkpointId);
    if (!checkpoint)
      return (await ctx.db.get("crdtCheckpoints", args.checkpointId))?.state === "ready";
    const blob = checkpoint.blobId ? await ctx.db.get("blobs", checkpoint.blobId) : null;
    if (!blob || blob.hash !== args.hash || blob.bytes !== args.bytes)
      throw new Error("CRDT checkpoint blob is missing.");
    const chunks = await ctx.db
      .query("blobChunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blob._id))
      .take(blob.chunks + 1);
    if (chunks.length !== blob.chunks || chunks.some((chunk, index) => chunk.ordinal !== index))
      throw new Error("CRDT checkpoint blob is incomplete.");
    await ctx.db.patch("blobs", blob._id, { state: "ready", updatedAt: readTime() });
    await ctx.db.patch("crdtCheckpoints", checkpoint._id, {
      state: "ready",
      updatedAt: readTime(),
    });
    return true;
  },
});

export const fail = internalMutation({
  args: { checkpointId: v.id("crdtCheckpoints"), failure: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const checkpoint = await requested(ctx, args.checkpointId);
    if (checkpoint)
      await ctx.db.patch("crdtCheckpoints", checkpoint._id, {
        state: "failed",
        failure: args.failure || "CRDT compaction failed.",
        updatedAt: readTime(),
      });
    return null;
  },
});

type SourcePage =
  | { kind: "complete" }
  | { kind: "failed"; failure: string }
  | {
      kind: "ready";
      chunks: Array<{ ordinal: number; bytes: ArrayBuffer; hash: string }>;
      effects: Array<{ bytes: ArrayBuffer; hash: string }>;
      continueCursor: string | null;
      isDone: boolean;
    };
function ready(
  chunks: Array<{ ordinal: number; bytes: ArrayBuffer; hash: string }>,
  effects: Array<{ bytes: ArrayBuffer; hash: string }>,
  continueCursor: string | null,
  isDone: boolean,
) {
  return { kind: "ready" as const, chunks, effects, continueCursor, isDone };
}
async function requested(ctx: any, checkpointId: any) {
  const checkpoint = await ctx.db.get("crdtCheckpoints", checkpointId);
  return checkpoint?.state === "requested" ? checkpoint : null;
}
function bytesEqual(left: ArrayBuffer, right: ArrayBuffer) {
  const a = new Uint8Array(left);
  const b = new Uint8Array(right);
  return a.byteLength === b.byteLength && a.every((value, index) => value === b[index]);
}
class Compactor {
  #exports: any;
  constructor() {
    this.#exports = instantiateCompact().exports;
  }
  import(bytes: ArrayBuffer) {
    const pointer = this.#exports.input_alloc(bytes.byteLength);
    try {
      new Uint8Array(this.#exports.memory.buffer, pointer, bytes.byteLength).set(
        new Uint8Array(bytes),
      );
      if (this.#exports.update_import(pointer, bytes.byteLength) !== 0) this.fail();
    } finally {
      this.#exports.input_free(pointer, bytes.byteLength);
    }
  }
  snapshot(max: number) {
    if (this.#exports.snapshot_export(max) !== 0) this.fail();
    return new Uint8Array(
      this.#exports.memory.buffer,
      this.#exports.output_pointer(),
      this.#exports.output_len(),
    );
  }
  fail(): never {
    throw new Error(
      new TextDecoder().decode(
        new Uint8Array(
          this.#exports.memory.buffer,
          this.#exports.error_pointer(),
          this.#exports.error_len(),
        ),
      ),
    );
  }
}
