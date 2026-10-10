import { v, type GenericId } from "convex/values";

import { local } from "../convex/embedded.generated";

/** A file of `bytes` bytes, every 4096th set so no page of it is all zeros, stored on the device. */
export const fileStore = local.action({
  args: { bytes: v.number() },
  handler: async (ctx, { bytes }): Promise<GenericId<"_storage">> => {
    const data = new Uint8Array(bytes);
    for (let at = 0; at < bytes; at += 4096) data[at] = (at >>> 12) & 255;
    return await ctx.storage.store(new Blob([data]));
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
