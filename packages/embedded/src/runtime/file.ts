import type { FileMetadata, FileStore, RuntimeStorageWriter } from "../storage/types";
import { changeSpan, type Core } from "./core";
import { getTimerTime } from "../lib/time";
import { createUploadUrl, readUploadToken } from "./upload";
import { randomId } from "../lib/random";
import { copyArrayBuffer, localStorageId, sha256Hex } from "../storage/file";
import { fullStore, type ServiceStore } from "./service";

export interface UploadUrl {
  expiresAt: number;
  source: string;
  used: boolean;
}

export interface StorageReaderService {
  getMetadata(storageId: string): Promise<FileMetadata | null>;
  getUrl(storageId: string): Promise<string | null>;
}

export interface StorageWriterService extends StorageReaderService {
  _handleUpload(url: string, blob: Blob): Promise<{ storageId: string }>;
  delete(storageId: string): Promise<void>;
  generateUploadUrl(): Promise<string>;
}

export interface StorageActionService extends StorageWriterService {
  get(storageId: string): Promise<Blob | null>;
  store(blob: Blob): Promise<string>;
}

export interface StorageServiceOptions {
  store?: RuntimeStorageWriter;
  generated?: string[];
}

const STORAGE_TABLES = ["_storage", "_pending_uploads", "_id_mappings"];
const NO_FILES = "Convex embedded runtime storage backend does not support local files.";

/** `ctx.storage` as a query sees it. */
export class FileReader implements StorageReaderService {
  protected readonly service: ServiceStore;

  constructor(
    protected readonly core: Core,
    protected readonly options: StorageServiceOptions = {},
  ) {
    this.service = fullStore(options.store ?? core.store);
  }

  async getMetadata(storageId: string): Promise<FileMetadata | null> {
    if (!this.service.file) {
      throw new Error("Convex embedded runtime storage backend does not support file metadata.");
    }
    return (await this.service.file.read(storageId)) ?? null;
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
    if (!this.service.blob) throw new Error(NO_FILES);
    const bytes = await this.service.blob.read(storageId);
    if (!bytes) return null;
    const metadata = this.service.file ? await this.service.file.read(storageId) : undefined;
    return new Blob([copyArrayBuffer(bytes)], { type: metadata?.contentType });
  }

  protected async write(blob: Blob, source?: string): Promise<string> {
    if (!this.service.file) throw new Error(NO_FILES);
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const storageId = localStorageId();
    const now = getTimerTime();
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
    changeSpan(this.core.trace, "local", STORAGE_TABLES, { writes: 3 });
    return storageId;
  }
}

/** `ctx.storage` as a mutation sees it: upload URLs it mints are recorded in `options.generated`. */
export class FileWriter extends FileReader implements StorageWriterService {
  async delete(storageId: string): Promise<void> {
    if (!this.service.file) throw new Error(NO_FILES);
    const url = this.core.objects.get(storageId);
    if (url && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
    this.core.objects.delete(storageId);
    await this.service.file.delete(storageId);
    changeSpan(this.core.trace, "local", STORAGE_TABLES, { deletes: 2 });
  }

  async generateUploadUrl(): Promise<string> {
    const token = randomId("upload");
    this.core.uploads.set(token, {
      expiresAt: getTimerTime() + 5 * 60_000,
      source: "generateUploadUrl",
      used: false,
    });
    const url = createUploadUrl(token);
    this.options.generated?.push(url);
    return url;
  }

  async _handleUpload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const token = readUploadToken(url);
    if (!token) throw new Error("Embedded upload URL is not local to this runtime.");
    const entry = this.core.uploads.get(token);
    if (!entry || entry.used || entry.expiresAt < getTimerTime()) {
      throw new Error("Embedded upload URL is expired or already used.");
    }
    entry.used = true;
    return { storageId: await this.write(blob, entry.source) };
  }
}

/** `ctx.storage` as an action sees it: it also reads and stores blobs directly. */
export class FileActions extends FileWriter implements StorageActionService {
  get(storageId: string): Promise<Blob | null> {
    return this.blob(storageId);
  }

  store(blob: Blob): Promise<string> {
    return this.write(blob);
  }
}
