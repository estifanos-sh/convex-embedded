import type { BlobUrlSurface, FileMetadata } from "../storage/types";
import type { NativeStoreObject } from "./runtime";

/**
 * A file's local URL on iOS and Android, which have no object URLs: a `file://` URL of a copy the
 * module writes from the store into the store's own cache directory, which `<Image>` and the
 * media players take as they take any local file. Giving it up removes the copy; closing the
 * store removes them all, and a process removes what an earlier one left.
 */
export class ExpoUrls implements BlobUrlSurface {
  constructor(private readonly native: NativeStoreObject) {}

  async write({ storageId, contentType }: FileMetadata): Promise<string | undefined> {
    return (await this.native.exportFile(storageId, contentType ?? null)) ?? undefined;
  }

  delete(url: string): void {
    this.native.releaseFile(url);
  }
}
