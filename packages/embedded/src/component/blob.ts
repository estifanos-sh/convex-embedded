import type { DataModelFromSchemaDefinition, GenericMutationCtx } from "convex/server";

import schema from "./schema";
import { read as readTime } from "./time";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type MutationCtx = GenericMutationCtx<DataModel>;

/**
 * Stores bytes that fit one chunk as a ready blob. The caller owns hash deduplication: an
 * unchecked insert leaves two blobs under one hash, which `by_hash` adoption then reads as one.
 */
export async function inlineBlobInsert(
  ctx: MutationCtx,
  bytes: ArrayBuffer,
  hash: string,
): Promise<DataModel["blobs"]["document"]["_id"]> {
  const now = readTime();
  const blobId = await ctx.db.insert("blobs", {
    hash,
    bytes: bytes.byteLength,
    chunks: 1,
    state: "ready",
    createdAt: now,
    updatedAt: now,
  });
  await ctx.db.insert("blobChunks", { blobId, ordinal: 0, bytes, hash });
  return blobId;
}
