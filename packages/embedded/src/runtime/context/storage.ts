import type { JSONValue } from "convex/values";
import type { ReadableByteStreamController } from "web-streams-polyfill";

import { streams } from "../chunks";
import { Blob } from "../globals/blobs/blob";
import { required } from "./expression";
import { Effect, Op, type Port } from "./port";
import { captured, present } from "./values";
import type { Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Fetched } from "../../../../../docs/spec/runtime/dispatch.yaml";

/** {@link Surfaced} */
export class Storage {
  constructor(protected readonly port: Port) {}

  /** {@link Surfaced} */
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
    return await this.port.read(Op.fileUrl, { storageId: captured(storageId) });
  }

  async getMetadata(storageId: unknown): Promise<unknown> {
    return await this.port.read(Op.fileMetadata, present("storageId", storageId));
  }
}

/** {@link Surfaced} */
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
    await this.port.write(Op.fileDelete, { storageId: captured(storageId) });
  }

  async store(blob: unknown, options?: { sha256?: string }): Promise<unknown> {
    return await this.file("fileStore", await StorageWriter.stored(blob, options));
  }

  async get(storageId: unknown): Promise<Blob | null> {
    return this.blob(storageId, await this.file("fileGet", { storageId: captured(storageId) }));
  }

  /** {@link Fetched} */
  async chunk(storageId: unknown, index: number): Promise<unknown> {
    return await this.file("fileChunk", { storageId: captured(storageId), index });
  }

  protected async file(
    name: "fileStore" | "fileGet" | "fileChunk",
    argument: JSONValue,
  ): Promise<unknown> {
    return name === "fileStore"
      ? await this.port.write(Op.fileStore, argument)
      : await this.port.read(Op[name], argument);
  }

  /** {@link Surfaced} */
  protected static async stored(
    blob: unknown,
    options: { sha256?: string } | undefined,
  ): Promise<{ [key: string]: JSONValue }> {
    if (!(blob instanceof Blob)) {
      throw new Error(
        "store() expects a Blob. If you are trying to store a Request, `await request.blob()` will give you the correct input.",
      );
    }
    const sha256 = options?.sha256;
    return {
      bytes: captured(await blob.arrayBuffer()),
      contentType: blob.type,
      ...(sha256 === undefined ? {} : { sha256 }),
    };
  }

  /** {@link Fetched} */
  protected blob(storageId: unknown, answer: unknown): Blob | null {
    if (typeof answer !== "object" || answer === null) return null;
    const size: unknown = Reflect.get(answer, "size");
    const chunk: unknown = Reflect.get(answer, "chunk");
    if (typeof size !== "number" || typeof chunk !== "number" || chunk <= 0) return null;
    const contentType: unknown = Reflect.get(answer, "contentType");
    const source = new Chunks(this, storageId, Math.ceil(size / chunk));
    const stream = new (streams().ReadableStream)<Uint8Array>(source);
    return Blob.fromStream(stream, size, typeof contentType === "string" ? contentType : "");
  }
}

/** {@link Fetched} */
class Chunks {
  readonly type = "bytes";
  #next = 0;

  constructor(
    private readonly storage: StorageWriter,
    private readonly storageId: unknown,
    private readonly count: number,
  ) {}

  async pull(controller: ReadableByteStreamController): Promise<void> {
    if (this.#next === this.count) return controller.close();
    const bytes = await this.storage.chunk(this.storageId, this.#next);
    this.#next += 1;
    if (!(bytes instanceof ArrayBuffer)) {
      return controller.error(new Error("The file's bytes are no longer stored."));
    }
    controller.enqueue(new Uint8Array(bytes));
  }
}

/** {@link Surfaced} */
export class ActionStorage extends StorageWriter {
  protected override async file(
    name: "fileStore" | "fileGet" | "fileChunk",
    argument: JSONValue,
  ): Promise<unknown> {
    return await this.port.effect(Effect[name], argument);
  }
}
