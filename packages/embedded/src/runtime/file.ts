import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { FileMetadata } from "../storage/types";
import type { Core } from "./core";
import type { Effects } from "./effects";
import type { ReadTracker } from "./query";
import { UploadToken } from "./upload-token";
import { fileMetadata, localStorageId } from "../storage/file";
import type { StoreBinding } from "../storage/binding";
import { owner } from "./doc";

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
    const local = await this.local(storageId);
    // A file another tab, another core or a sync deleted keeps its cached URL here; only the
    // store says whether it still exists.
    const metadata = await this.metadata(local);
    if (metadata === undefined) {
      this.core.objects.delete(local);
      return null;
    }
    const url = await this.core.objects.open(metadata, this.tracker?.lease);
    return url ?? null;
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
    return (await this.service.blob.read(metadata)) ?? null;
  }

  /**
   * Stores `blob`: its bytes streamed into a stage a chunk at a time by the host's `Blob`, then
   * published with the file's metadata in one commit, which refuses a digest other than
   * `digest`. A stage the publish did not take is dropped. With `url`, the upload URL's token
   * is spent first.
   */
  protected async write(
    blob: Blob,
    contentType: string,
    source?: string,
    digest?: string,
    url?: string,
  ): Promise<string> {
    const storageId = localStorageId();
    const now = this.core.now();
    const stage = await this.service.file.stage(url);
    try {
      await this.service.blob.write(stage, blob);
    } catch (error) {
      this.service.file.release(stage.op);
      throw error;
    }
    await this.service.file.write(stage.op, {
      storageId,
      ...(contentType ? { contentType } : {}),
      ...(source === undefined ? {} : { source }),
      ...(digest === undefined ? {} : { sha256: digest }),
      createdTime: now,
      updatedTime: now,
    });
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
    const url = UploadToken.encode(await this.service.upload.url.write());
    this.effects?.upload(url);
    return url;
  }

  /**
   * Stores an upload's bytes behind a URL minted in the partition the store stands in; run as an
   * exclusive call, which the core grants only there, so the token's check and the write see one
   * partition.
   */
  async _handleUpload(
    url: string,
    blob: Blob,
    contentType: string,
  ): Promise<{ storageId: string }> {
    const token = UploadToken.decode(url);
    if (!token)
      throw new EmbeddedInvalidArgumentError("Embedded upload URL is not local to this runtime.");
    return {
      storageId: await this.write(blob, contentType, "generateUploadUrl", undefined, token),
    };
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
    const storageId = await this.fenced(() =>
      this.write(blob, blob.type, undefined, options?.sha256),
    );
    this.changed();
    return storageId;
  }

  override async delete(storageId: string): Promise<void> {
    await this.fenced(() => super.delete(storageId));
    this.changed();
  }
}
