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

/** Reads the stored file whole, answering its length. */
export const fileGet = local.action({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }): Promise<number | null> =>
    (await (await ctx.storage.get(id))?.arrayBuffer())?.byteLength ?? null,
});

/** The stored file's local URL. */
export const fileUrl = local.action({
  args: { id: v.id("_storage") },
  handler: (ctx, { id }): Promise<string | null> => ctx.storage.getUrl(id),
});
