import { required } from "./expression";
import { Effect, Op, type Port } from "./port";

/**
 * `ctx.storage` as Convex's `setupStorageReader`, `setupStorageWriter` and
 * `setupStorageActionWriter` build it (`convex/server/impl/storage_impl.ts`, convex 1.48,
 * Apache-2.0): a query reads URLs and metadata; a mutation also deletes, makes upload URLs, and
 * stores and gets blobs inside its transaction, each a port call; an action stores and gets them
 * as effects it awaits. A handler receives `surface()`, a plain object of functions in Convex's key
 * order, as Convex's `ctx.storage` is.
 */
export class Storage {
  constructor(protected readonly port: Port) {}

  /** The functions a surface holds, made once: a run's `ctx.storage` is a new object of them. */
  protected readonly reads = {
    getUrl: (storageId: unknown) => this.getUrl(storageId),
    getMetadata: (storageId: unknown) => this.getMetadata(storageId),
  };

  surface(): Record<string, unknown> {
    const { getUrl, getMetadata } = this.reads;
    return { getUrl, getMetadata };
  }

  async getUrl(storageId: unknown): Promise<unknown> {
    required(storageId, 1, "getUrl", "storageId");
    return await this.port.read(Op.fileUrl, { storageId });
  }

  async getMetadata(storageId: unknown): Promise<unknown> {
    return await this.port.read(Op.fileMetadata, { storageId });
  }
}

/** `ctx.storage` in a mutation. */
export class StorageWriter extends Storage {
  private readonly writes = {
    generateUploadUrl: () => this.generateUploadUrl(),
    delete: (storageId: unknown) => this.delete(storageId),
    store: (blob: unknown, options?: { sha256?: string }) => this.store(blob, options),
    get: (storageId: unknown) => this.get(storageId),
  };

  override surface(): Record<string, unknown> {
    const { generateUploadUrl, store, get } = this.writes;
    const { getUrl, getMetadata } = this.reads;
    return { generateUploadUrl, delete: this.writes.delete, store, get, getUrl, getMetadata };
  }

  async generateUploadUrl(): Promise<unknown> {
    return await this.port.write(Op.uploadUrl, {});
  }

  async delete(storageId: unknown): Promise<void> {
    await this.port.write(Op.fileDelete, { storageId });
  }

  async store(blob: unknown, options?: { sha256?: string }): Promise<unknown> {
    return await this.port.write(Op.fileStore, await StorageWriter.stored(blob, options));
  }

  async get(storageId: unknown): Promise<Blob | null> {
    return StorageWriter.blob(await this.port.read(Op.fileGet, { storageId }));
  }

  /** What `store(blob, options)` hands the core, as Convex's `storageStore` takes it. */
  protected static async stored(
    blob: unknown,
    options: { sha256?: string } | undefined,
  ): Promise<{ bytes: ArrayBuffer; contentType: string; sha256: string | undefined }> {
    if (!(blob instanceof Blob)) {
      throw new Error(
        "store() expects a Blob. If you are trying to store a Request, `await request.blob()` will give you the correct input.",
      );
    }
    return { bytes: await blob.arrayBuffer(), contentType: blob.type, sha256: options?.sha256 };
  }

  /** The Blob a `get` answers: the file's bytes and type, or `null`. */
  protected static blob(answer: unknown): Blob | null {
    if (typeof answer !== "object" || answer === null || !("bytes" in answer)) return null;
    const { bytes } = answer;
    const contentType = "contentType" in answer ? answer.contentType : null;
    if (!(bytes instanceof ArrayBuffer)) return null;
    return new Blob([bytes], { type: typeof contentType === "string" ? contentType : "" });
  }
}

/** `ctx.storage` in an action. */
export class ActionStorage extends StorageWriter {
  override async store(blob: unknown, options?: { sha256?: string }): Promise<unknown> {
    return await this.port.effect(Effect.fileStore, await StorageWriter.stored(blob, options));
  }

  override async get(storageId: unknown): Promise<Blob | null> {
    return StorageWriter.blob(await this.port.effect(Effect.fileGet, { storageId }));
  }
}
