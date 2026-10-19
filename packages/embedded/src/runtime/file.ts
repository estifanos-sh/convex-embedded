import { localStorageId } from "../storage/file";
import type { Core } from "./core";
import { UploadToken } from "./upload-token";
import { EmbeddedInvalidArgumentError } from "../lib/error";

export const STORAGE_TABLES = ["_storage", "_pending_uploads", "_id_mappings"];

/**
 * A file the application posted to a local upload URL: its bytes streamed into a stage the core
 * lends a chunk at a time by the host's `Blob`, then published with the file's metadata in one
 * commit. The URL's token is spent first, in the partition the store stands in.
 */
export class Uploads {
  constructor(private readonly core: Core) {}

  async handle(url: string, blob: Blob, contentType: string): Promise<{ storageId: string }> {
    const token = UploadToken.decode(url);
    if (!token)
      throw new EmbeddedInvalidArgumentError("Embedded upload URL is not local to this runtime.");
    const { store } = this.core;
    const storageId = localStorageId();
    const now = this.core.now();
    const stage = await store.file.stage(token);
    try {
      await store.blob.write(stage, blob);
    } catch (error) {
      store.file.release(stage.op);
      throw error;
    }
    await store.file.write(stage.op, {
      storageId,
      ...(contentType ? { contentType } : {}),
      source: "generateUploadUrl",
      createdTime: now,
      updatedTime: now,
    });
    this.core.trace.change("local", STORAGE_TABLES, { writes: 3 });
    return { storageId };
  }
}
