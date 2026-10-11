import BlobManager from "react-native/Libraries/Blob/BlobManager";
import { has } from "react-native/Libraries/Blob/BlobRegistry";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { number, record, text } from "../lib/record";
import { getWallTime } from "../lib/time";
import type { BlobSurface, FileStage } from "../storage/types";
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

  constructor(private readonly native: NativeStoreObject) {
    this.url = new ExpoUrls(native);
  }

  async write({ stage, chunk }: FileStage, blob: Blob): Promise<void> {
    const data = record(record(blob)?.data);
    const blobId = text(data?.blobId);
    const offset = number(data?.offset);
    if (blobId === undefined || offset === undefined)
      throw new EmbeddedInvalidArgumentError(
        "ctx.storage.store takes a React Native Blob on iOS and Android.",
      );
    this.reading.add(blob);
    try {
      await this.native.importBlob(blobId, offset, blob.size, stage, chunk);
    } finally {
      this.reading.delete(blob);
    }
  }

  async read(key: string, contentType: string | undefined): Promise<Blob | undefined> {
    const type = contentType ?? "";
    const held = this.held.get(key);
    const collector = held?.collector.deref();
    if (held !== undefined && collector !== undefined && has(held.blobId) !== false)
      return BlobManager.createFromOptions({
        blobId: held.blobId,
        offset: 0,
        size: held.size,
        type,
        lastModified: getWallTime(),
        __collector: collector,
      });
    this.held.delete(key);
    const exported = await this.native.exportBlob(key);
    if (exported === null) return undefined;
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
}

/** A file's bytes in the blob module, and the collector that releases them. */
interface Held {
  readonly blobId: string;
  readonly size: number;
  readonly collector: WeakRef<object>;
}
