import BlobManager from "react-native/Libraries/Blob/BlobManager";
import { has } from "react-native/Libraries/Blob/BlobRegistry";
import { EmbeddedInadmissibleError, EmbeddedInvalidArgumentError } from "../lib/error";
import { number, record, text } from "../lib/record";
import { getWallTime } from "../lib/time";
import type { Transfer } from "../storage/call";
import type { BlobSurface, FileMetadata, FileSurface } from "../storage/types";
import type { NativeStoreObject } from "./runtime";
import { ExpoUrls } from "./urls";

/**
 * React Native's `Blob` on iOS and Android: a view (`blobId`, `offset`, `size`) of bytes its native
 * blob module holds, with no `arrayBuffer` and built from no bytes. The module moves a file's bytes
 * between that blob module and the store natively, a chunk at a time into a stage, so no byte of
 * a file reaches JavaScript; a read registers the Blob as React Native's networking does.
 */
export class ExpoBlobs implements BlobSurface {
  readonly url: ExpoUrls;
  /**
   * The Blobs whose bytes the module is reading: React Native's blob module holds a Blob's bytes
   * only until Hermes collects the last Blob over them (`BlobManager`'s collector releases them),
   * and nothing else need hold one while the module reads it.
   */
  private readonly reading = new Set<Blob>();
  /**
   * The bytes the blob module holds for each file a read handed out, by the file's local id, whose
   * bytes never change. On Android the module holds them as one Java array, so a read while a Blob
   * over them lives shares them as `slice` does, through the Blob's collector, instead of copying
   * the file onto the heap again. They are gone once Hermes collects the collector or every Blob
   * over them is closed.
   */
  private readonly held = new Map<string, Held>();
  /**
   * The export under way for each file, which every read of it awaits: the first to resume builds
   * the Blob and its collector, and the rest share them, so concurrent reads copy the file once.
   */
  private readonly exporting = new Map<
    string,
    Promise<{ blobId: string; size: number } | { refused: string } | null>
  >();

  constructor(
    private readonly native: NativeStoreObject,
    private readonly files: Pick<FileSurface, "open" | "release">,
  ) {
    this.url = new ExpoUrls(native, files);
  }

  async write({ op, chunk }: Transfer, blob: Blob): Promise<void> {
    const data = record(record(blob)?.data);
    const blobId = text(data?.blobId);
    const offset = number(data?.offset);
    if (blobId === undefined || offset === undefined)
      throw new EmbeddedInvalidArgumentError(
        "ctx.storage.store takes a React Native Blob on iOS and Android.",
      );
    this.reading.add(blob);
    try {
      await this.native.importBlob(blobId, offset, blob.size, op, chunk);
    } finally {
      this.reading.delete(blob);
    }
  }

  async read({ storageId: key, sha256, contentType }: FileMetadata): Promise<Blob | undefined> {
    const type = contentType ?? "";
    const shared = this.share(key, type);
    if (shared !== undefined) return shared;
    let exporting = this.exporting.get(key);
    if (exporting === undefined) {
      exporting = this.export(key, sha256).finally(() => this.exporting.delete(key));
      this.exporting.set(key, exporting);
    }
    const exported = await exporting;
    if (exported === null) {
      this.held.delete(key);
      return undefined;
    }
    if ("refused" in exported)
      throw new EmbeddedInadmissibleError("limitExceeded", { message: exported.refused });
    const again = this.share(key, type, exported.blobId);
    if (again !== undefined) return again;
    const blob = BlobManager.createFromOptions({
      blobId: exported.blobId,
      offset: 0,
      size: exported.size,
      type,
      lastModified: getWallTime(),
    });
    const made = record(record(record(blob)?.data)?.__collector);
    if (made !== undefined)
      this.held.set(key, {
        blobId: exported.blobId,
        size: exported.size,
        collector: new WeakRef(made),
      });
    return blob;
  }

  private async export(
    key: string,
    sha256: string,
  ): Promise<{ blobId: string; size: number } | { refused: string } | null> {
    const body = await this.files.open(sha256);
    if (body === undefined) return null;
    try {
      return await this.native.exportBlob(key, body.op, body.size);
    } finally {
      this.files.release(body.op);
    }
  }

  /** A Blob over the bytes `key`'s live Blobs hold (those of `blobId`, when named), else none. */
  private share(key: string, type: string, blobId?: string): Blob | undefined {
    const held = this.held.get(key);
    const collector = held?.collector.deref();
    if (
      held === undefined ||
      collector === undefined ||
      has(held.blobId) === false ||
      (blobId !== undefined && held.blobId !== blobId)
    )
      return undefined;
    return BlobManager.createFromOptions({
      blobId: held.blobId,
      offset: 0,
      size: held.size,
      type,
      lastModified: getWallTime(),
      __collector: collector,
    });
  }
}

/** A file's bytes in the blob module, and the collector that releases them. */
interface Held {
  readonly blobId: string;
  readonly size: number;
  readonly collector: WeakRef<object>;
}
