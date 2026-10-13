import { v, type GenericId } from "convex/values";

import { local } from "../convex/embedded.generated";

/**
 * A file of `bytes` bytes stored on the device, built of text parts: React Native's `Blob` takes
 * strings and Blobs but no `ArrayBuffer` or typed array, and this runs there too.
 */
export const fileStore = local.action({
  args: { bytes: v.number() },
  handler: async (ctx, { bytes }): Promise<GenericId<"_storage">> => {
    const page = "convex-embedded".padEnd(4096, ".");
    const parts = Array.from({ length: Math.floor(bytes / page.length) }, () => page);
    parts.push(page.slice(0, bytes % page.length));
    return await ctx.storage.store(new Blob(parts));
  },
});

/**
 * Reads the stored file whole `reads` times at once, answering their lengths: `get` builds the
 * Blob of every chunk, and its size is read off it, since React Native's `Blob` has no
 * `arrayBuffer`.
 */
export const fileGet = local.action({
  args: { id: v.id("_storage"), reads: v.number() },
  handler: async (ctx, { id, reads }): Promise<(number | null)[]> =>
    await Promise.all(
      Array.from({ length: reads }, async () => (await ctx.storage.get(id))?.size ?? null),
    ),
});

/** The stored file's local URL. */
export const fileUrl = local.action({
  args: { id: v.id("_storage") },
  handler: (ctx, { id }): Promise<string | null> => ctx.storage.getUrl(id),
});

/**
 * A file of `bytes` bytes whose every page carries `salt`, so files of one size are files of
 * their own content.
 */
export const fileSalted = local.action({
  args: { bytes: v.number(), salt: v.string() },
  handler: async (ctx, { bytes, salt }): Promise<GenericId<"_storage">> => {
    const page = `convex-embedded ${salt} `.padEnd(4096, ".");
    const parts = Array.from({ length: Math.floor(bytes / page.length) }, () => page);
    parts.push(page.slice(0, bytes % page.length));
    return await ctx.storage.store(new Blob(parts));
  },
});

/** The lowercase hex SHA-256 of the bytes the device holds of `id`, or `null` while it holds none. */
export const fileDigest = local.action({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }): Promise<string | null> => {
    const blob = await ctx.storage.get(id);
    if (blob === null) return null;
    const digest = await crypto.subtle.digest("SHA-256", await blob.arrayBuffer());
    return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join(
      "",
    );
  },
});
