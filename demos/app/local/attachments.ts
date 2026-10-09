import { api } from "../convex/_generated/api.js";
import { local } from "../convex/embedded.generated.js";
import { v } from "convex/values";

/**
 * Stores a file on this device and attaches it to a document, online or offline: the device
 * uploads the file before the attachment's replay reaches the deployment.
 */
export const attach = local.action({
  args: {
    bytes: v.bytes(),
    contentType: v.string(),
    documentId: v.id("documents"),
    name: v.string(),
    token: v.string(),
  },
  returns: v.string(),
  handler: async (ctx, { bytes, contentType, documentId, name, token }) => {
    const storageId = await ctx.storage.store(new Blob([bytes], { type: contentType }));
    const stored = await ctx.storage.get(storageId);
    if (stored === null || stored.size !== bytes.byteLength) {
      throw new Error("The stored file does not match the chosen one.");
    }
    await ctx.runMutation(api.files.attach, {
      contentType,
      documentId,
      name,
      size: stored.size,
      storageId,
      token,
    });
    return token;
  },
});
