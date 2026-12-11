import { localStorageId } from "../storage/file";
import type { Core } from "./core";
import { UploadToken } from "./upload-token";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { Uploaded } from "../../../../docs/spec/runtime/client.yaml";

export const STORAGE_TABLES = ["_storage", "_pending_uploads", "_id_mappings"];

/** {@link Uploaded} */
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
    return { storageId };
  }
}
