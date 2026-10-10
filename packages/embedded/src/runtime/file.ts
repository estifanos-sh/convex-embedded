import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { FileMetadata, FileStore } from "../storage/types";
import type { Core } from "./core";
import type { Effects } from "./effects";
import type { ReadTracker } from "./query";
import { getTimerTime } from "../lib/time";
import { UploadToken } from "./upload-token";
import { randomId } from "../lib/random";
import { fileMetadata, localStorageId, owned, sha256Base64, sha256Hex } from "../storage/file";
import type { StoreBinding } from "../storage/binding";
import { owner } from "./doc";

export interface UploadUrl {
  expiresAt: number;
  /** The identity partition the URL was minted in: it stores only into that partition. */
  partition: string | undefined;
  source: string;
}

export const STORAGE_TABLES = ["_storage", "_pending_uploads", "_id_mappings"];

/** `ctx.storage` as a query sees it. */
export class FileReader {
  protected readonly service: StoreBinding;

  /** @param tracker Records each file read, so a watch re-runs when the files it read change. */
  constructor(
    protected readonly core: Core,
    private readonly tracker?: ReadTracker,
  ) {
    this.service = core.store;
  }

  async getMetadata(storageId: string): Promise<ReturnType<typeof fileMetadata> | null> {
    const metadata = await this.metadata(storageId);
    return metadata === undefined ? null : fileMetadata(metadata);
  }

  async getUrl(storageId: string): Promise<string | null> {
    if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return null;
    const local = await this.local(storageId);
    // A file another tab, another core or a sync deleted keeps its cached URL here; only the
    // store says whether it still exists.
    const metadata = await this.metadata(local);
    if (metadata === undefined) {
      this.core.objects.delete(local);
      return null;
    }
    const cached = this.core.objects.get(local);
    const url = cached ?? (await this.object(local));
    if (url === undefined) return null;
    if (this.tracker?.url === undefined) this.core.objects.pin(local);
    else this.tracker.url(local);
    return url;
  }

  private async object(local: string): Promise<string | undefined> {
    const blob = await this.blob(local);
    if (!blob) return undefined;
    const url = URL.createObjectURL(blob);
    this.core.objects.set(local, url);
    return url;
  }

  /**
   * The file `storageId` names, by the id this device minted or the hosted id it maps to. A hosted
   * file a held page names stays mapped until its bytes land, and the run waits for them.
   */
  protected async metadata(storageId: string): Promise<FileMetadata | undefined> {
    const local = await this.local(storageId);
    const metadata = await this.service.file.read(local);
    if (
      metadata === undefined &&
      (await this.service.id.read("_storage", local))?.mapping === "mapped"
    )
      this.tracker?.wait?.();
    return metadata;
  }

  /** The device's own id for `storageId`: itself when this device minted it, else its mapping. */
  protected async local(storageId: string): Promise<string> {
    this.tracker?.table("_storage");
    if (owner(storageId) !== undefined) return storageId;
    return (await this.service.id.hosted.read("_storage", storageId))?.localId ?? storageId;
  }

  protected async blob(storageId: string): Promise<Blob | null> {
    const local = await this.local(storageId);
    const metadata = await this.metadata(local);
    if (metadata === undefined) return null;
    const bytes = await this.service.blob.read(local);
    if (!bytes) return null;
    return new Blob([owned(bytes)], { type: metadata.contentType });
  }

  protected async write(
    bytes: Uint8Array,
    contentType: string,
    source?: string,
    digest?: string,
  ): Promise<string> {
    const storageId = localStorageId();
    const now = this.core.now();
    const sha256 = await sha256Hex(bytes);
    if (digest !== undefined && digest !== sha256Base64(sha256)) {
      throw new EmbeddedInvalidArgumentError(
        `The stored file's sha256 ${sha256Base64(sha256)} does not match the expected ${digest}.`,
      );
    }
    const metadata: FileMetadata = {
      storageId,
      sha256,
      size: bytes.byteLength,
      contentType: contentType || undefined,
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
 * `ctx.storage` as a mutation sees it: upload URLs it mints are recorded in `effects`, for its push
 * envelope, and a delete rides the outermost commit, so a handler that throws deletes nothing and
 * the rest of the transaction reads the file as gone.
 */
export class FileWriter extends FileReader {
  constructor(
    core: Core,
    private readonly effects?: Effects,
  ) {
    super(core);
  }

  override async getMetadata(storageId: string): Promise<ReturnType<typeof fileMetadata> | null> {
    return (await this.deleted(storageId)) ? null : super.getMetadata(storageId);
  }

  override async getUrl(storageId: string): Promise<string | null> {
    return (await this.deleted(storageId)) ? null : super.getUrl(storageId);
  }

  async delete(storageId: string): Promise<void> {
    const local = await this.local(storageId);
    if ((await this.deleted(local)) || (await this.service.file.read(local)) === undefined) {
      throw new EmbeddedInvalidArgumentError(`File ${storageId} not found`);
    }
    const gone = (): void => this.core.objects.delete(local);
    if (this.effects) {
      this.effects.delete(local);
      this.effects.after(gone);
    } else {
      await this.service.file.delete(local);
      gone();
      this.core.trace.change("local", STORAGE_TABLES, { deletes: 2 });
    }
  }

  private async deleted(storageId: string): Promise<boolean> {
    return this.effects?.deletes.has(await this.local(storageId)) === true;
  }

  async generateUploadUrl(): Promise<string> {
    const token = randomId("upload");
    const now = getTimerTime();
    // Every URL lives the same span, so the oldest entries are the expired ones.
    for (const [held, entry] of this.core.uploads) {
      if (entry.expiresAt >= now) break;
      this.core.uploads.delete(held);
    }
    this.core.uploads.set(token, {
      expiresAt: now + 5 * 60_000,
      partition: this.core.partition,
      source: "generateUploadUrl",
    });
    const url = UploadToken.encode(token);
    this.effects?.upload(url);
    return url;
  }

  /**
   * Stores an upload's bytes behind a URL minted in the partition the store stands in; run in
   * the store queue, so the check, the hash and the write see one partition.
   */
  async _handleUpload(
    url: string,
    bytes: Uint8Array,
    contentType: string,
  ): Promise<{ storageId: string }> {
    const token = UploadToken.decode(url);
    if (!token)
      throw new EmbeddedInvalidArgumentError("Embedded upload URL is not local to this runtime.");
    const entry = this.core.uploads.get(token);
    if (!entry || entry.expiresAt < getTimerTime() || entry.partition !== this.core.partition) {
      throw new EmbeddedInvalidArgumentError("Embedded upload URL is expired or already used.");
    }
    this.core.uploads.delete(token);
    return { storageId: await this.write(bytes, contentType, entry.source) };
  }
}

/**
 * `ctx.storage` as a local action sees it: it also reads and stores blobs directly. An action is
 * no transaction, so a store or delete commits at once, and `changed` tells the runtime's watches
 * and the upload loop.
 */
export class FileActions extends FileWriter {
  /**
   * @param fenced Runs a store operation in the store queue while the store still stands in the
   * partition the action began in, and refuses it once the store has left.
   */
  constructor(
    core: Core,
    private readonly changed: () => void,
    private readonly fenced: <T>(work: () => Promise<T>) => Promise<T>,
  ) {
    super(core);
  }

  get(storageId: string): Promise<Blob | null> {
    return this.fenced(() => this.blob(storageId));
  }

  override getMetadata(storageId: string): Promise<ReturnType<typeof fileMetadata> | null> {
    return this.fenced(() => super.getMetadata(storageId));
  }

  override getUrl(storageId: string): Promise<string | null> {
    return this.fenced(() => super.getUrl(storageId));
  }

  async store(blob: Blob, options?: { sha256?: string }): Promise<string> {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const storageId = await this.fenced(() =>
      this.write(bytes, blob.type, undefined, options?.sha256),
    );
    this.changed();
    return storageId;
  }

  override async delete(storageId: string): Promise<void> {
    await this.fenced(() => super.delete(storageId));
    this.changed();
  }
}
