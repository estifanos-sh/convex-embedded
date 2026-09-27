import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import type { FileMetadata, FileStore } from "../storage/types";
import type { Core } from "./core";
import { getTimerTime } from "../lib/time";
import { UploadToken } from "./upload-token";
import { randomId } from "../lib/random";
import { copyArrayBuffer, fileMetadata, localStorageId, sha256Hex } from "../storage/file";
import { fullStore, type ServiceStore } from "./service";

export interface UploadUrl {
  expiresAt: number;
  source: string;
  used: boolean;
}

export const STORAGE_TABLES = ["_storage", "_pending_uploads", "_id_mappings"];
const NO_FILES = "Convex embedded runtime storage backend does not support local files.";

/** `ctx.storage` as a query sees it. */
export class FileReader {
  protected readonly service: ServiceStore;

  constructor(protected readonly core: Core) {
    this.service = fullStore(core.store);
  }

  async getMetadata(storageId: string): Promise<ReturnType<typeof fileMetadata> | null> {
    if (!this.service.file) {
      throw new EmbeddedUnsupportedError(
        "Convex embedded runtime storage backend does not support file metadata.",
      );
    }
    const metadata = await this.service.file.read(storageId);
    return metadata === undefined ? null : fileMetadata(metadata);
  }

  async getUrl(storageId: string): Promise<string | null> {
    if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return null;
    const cached = this.core.objects.get(storageId);
    if (cached) return cached;
    const blob = await this.blob(storageId);
    if (!blob) return null;
    const url = URL.createObjectURL(blob);
    this.core.objects.set(storageId, url);
    return url;
  }

  protected async blob(storageId: string): Promise<Blob | null> {
    if (!this.service.blob) throw new EmbeddedUnsupportedError(NO_FILES);
    const bytes = await this.service.blob.read(storageId);
    if (!bytes) return null;
    const metadata = this.service.file ? await this.service.file.read(storageId) : undefined;
    return new Blob([copyArrayBuffer(bytes)], { type: metadata?.contentType });
  }

  protected async write(blob: Blob, source?: string): Promise<string> {
    if (!this.service.file) throw new EmbeddedUnsupportedError(NO_FILES);
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const storageId = localStorageId();
    const now = Math.trunc(getTimerTime());
    const sha256 = await sha256Hex(bytes);
    const metadata: FileMetadata = {
      storageId,
      sha256,
      size: bytes.byteLength,
      contentType: blob.type || undefined,
      ...(source === undefined ? {} : { source }),
      createdTime: now,
      updatedTime: now,
    };
    const input: FileStore = { bytes, metadata };
    await this.service.file.write(input);
    this.core.trace.change("local", STORAGE_TABLES, { writes: 3 });
    return storageId;
  }
}

/**
 * `ctx.storage` as a mutation sees it: upload URLs it mints are recorded in `generated`, and a
 * delete waits in `pending` until the mutation commits, so a handler that throws deletes nothing.
 */
export class FileWriter extends FileReader {
  /** @param generated Receives every upload URL a mutation mints, for its push envelope. */
  constructor(
    core: Core,
    private readonly generated?: string[],
    private readonly pending?: Array<() => Promise<void>>,
  ) {
    super(core);
  }

  async delete(storageId: string): Promise<void> {
    if (!this.service.file) throw new EmbeddedUnsupportedError(NO_FILES);
    if ((await this.service.file.read(storageId)) === undefined) {
      throw new EmbeddedInvalidArgumentError(`File ${storageId} not found`);
    }
    const apply = async (): Promise<void> => {
      if (!this.service.file) throw new EmbeddedUnsupportedError(NO_FILES);
      const url = this.core.objects.get(storageId);
      if (url && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
      this.core.objects.delete(storageId);
      await this.service.file.delete(storageId);
      this.core.trace.change("local", STORAGE_TABLES, { deletes: 2 });
    };
    if (this.pending) this.pending.push(apply);
    else await apply();
  }

  async generateUploadUrl(): Promise<string> {
    const token = randomId("upload");
    this.core.uploads.set(token, {
      expiresAt: getTimerTime() + 5 * 60_000,
      source: "generateUploadUrl",
      used: false,
    });
    const url = UploadToken.encode(token);
    this.generated?.push(url);
    return url;
  }

  async _handleUpload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const token = UploadToken.decode(url);
    if (!token)
      throw new EmbeddedInvalidArgumentError("Embedded upload URL is not local to this runtime.");
    const entry = this.core.uploads.get(token);
    if (!entry || entry.used || entry.expiresAt < getTimerTime()) {
      throw new EmbeddedInvalidArgumentError("Embedded upload URL is expired or already used.");
    }
    entry.used = true;
    return { storageId: await this.write(blob, entry.source) };
  }
}

/** `ctx.storage` as an action sees it: it also reads and stores blobs directly. */
export class FileActions extends FileWriter {
  get(storageId: string): Promise<Blob | null> {
    return this.blob(storageId);
  }

  store(blob: Blob): Promise<string> {
    return this.write(blob);
  }
}
