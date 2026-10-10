import BlobManager from "react-native/Libraries/Blob/BlobManager";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { number, record, text } from "../lib/record";
import { getWallTime } from "../lib/time";
import type { BlobSurface, FileBody, FileStage } from "../storage/types";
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

  async read(body: FileBody, contentType: string | undefined): Promise<Blob | undefined> {
    const blobId = await this.native.exportBlob(body.content, body.size);
    if (blobId === null) return undefined;
    return BlobManager.createFromOptions({
      blobId,
      offset: 0,
      size: body.size,
      type: contentType ?? "",
      lastModified: getWallTime(),
    });
  }
}
