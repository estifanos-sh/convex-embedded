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
 * Stores a file on this device and attaches it to a shared page, online or offline: the device
 * uploads the file before the attachment's replay reaches the deployment. A private page's file is
 * posted to `files:generateUploadUrl`'s URL and named by `blocks:sealedImage`, which seals it: a
 * file stored here stays plain (docs/spec/fields/sealed.yaml, File).
 */
export const attach = local.action({
  args: {
    bytes: v.bytes(),
    contentType: v.string(),
    space: v.id("spaces"),
    page: v.id("pages"),
    name: v.string(),
    token: v.string(),
  },
  returns: v.string(),
  handler: async (ctx, { bytes, contentType, space, page, name, token }) => {
    const { storageId, size } = await store(ctx, bytes, contentType);
    await ctx.runMutation(api.files.attach, {
      contentType,
      space,
      page,
      name,
      size,
      storageId,
      token,
    });
    return token;
  },
});

/**
 * Stores an image (or any file) on this device and places it as a block of a shared page
 * (`blocks:image`), online or offline: the device uploads the file before the block's replay
 * reaches the deployment.
 */
export const image = local.action({
  args: {
    bytes: v.bytes(),
    contentType: v.string(),
    space: v.id("spaces"),
    page: v.id("pages"),
    name: v.string(),
    token: v.string(),
    parent: v.union(v.id("blocks"), v.null()),
    after: v.union(v.id("blocks"), v.null()),
    width: v.number(),
    height: v.number(),
  },
  returns: v.string(),
  handler: async (ctx, { bytes, ...block }) => {
    const { storageId, size } = await store(ctx, bytes, block.contentType);
    const id = await ctx.runMutation(api.blocks.image, { ...block, size, storageId });
    if (typeof id !== "string") throw new Error("The image block was not placed.");
    return id;
  },
});
