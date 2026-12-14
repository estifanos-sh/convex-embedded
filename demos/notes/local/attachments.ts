import { api } from "../convex/_generated/api.js";
import type { Id } from "../convex/_generated/dataModel.js";
import { local } from "../convex/_embedded/local.js";
import { v } from "convex/values";

/** Stores the bytes on this device, checked against what was chosen. */
async function store(
  ctx: {
    storage: {
      store(blob: Blob): Promise<Id<"_storage">>;
      get(id: Id<"_storage">): Promise<Blob | null>;
    };
  },
  bytes: ArrayBuffer,
  contentType: string,
) {
  const storageId = await ctx.storage.store(new Blob([bytes], { type: contentType }));
  const stored = await ctx.storage.get(storageId);
  if (stored === null || stored.size !== bytes.byteLength) {
    throw new Error("The stored file does not match the chosen one.");
  }
  return { storageId, size: stored.size };
}

/**
 * Stores an image (or any file) on this device and places it as a block of a shared page
 * (`blocks:image`), online or offline, for a host whose client posts no bytes to an upload URL:
 * the device uploads the file before the block's replay reaches the deployment. A file stored
 * here stays plain, so a private page's file is posted to `files:generateUploadUrl`'s URL and
 * named by `blocks:image`, which seals it (docs/spec/fields/sealed.yaml, File).
 */
export const image = local.action({
  args: {
    bytes: v.bytes(),
    contentType: v.string(),
    space: v.id("spaces"),
    page: v.id("pages"),
    token: v.string(),
    parent: v.union(v.string(), v.null()),
    after: v.union(v.string(), v.null()),
    key: v.string(),
    props: v.record(v.string(), v.any()),
  },
  returns: v.string(),
  handler: async (ctx, { bytes, contentType, props, ...block }) => {
    const { storageId } = await store(ctx, bytes, contentType);
    const type = contentType.startsWith("image/") ? "image" : "file";
    const id = await ctx.runMutation(api.blocks.image, { ...block, file: storageId, type, props });
    if (typeof id !== "string") throw new Error("The image block was not placed.");
    return id;
  },
});
