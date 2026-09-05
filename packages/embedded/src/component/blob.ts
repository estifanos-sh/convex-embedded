import type { DataModelFromSchemaDefinition, GenericMutationCtx } from "convex/server";

import schema from "./schema";
import { read as readTime } from "./time";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type MutationCtx = GenericMutationCtx<DataModel>;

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
