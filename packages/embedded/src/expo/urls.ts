import type { BlobUrlSurface, FileMetadata, FileSurface } from "../storage/types";
import type { NativeStoreObject } from "./runtime";

/**
 * A file's local URL on iOS and Android, which have no object URLs: a `file://` URL of a copy the
 * module writes from the store into the store's own cache directory, which `<Image>` and the
 * media players take as they take any local file. Giving it up removes the copy; closing the
 * store removes them all, and a process removes what an earlier one left.
 */
export class ExpoUrls implements BlobUrlSurface {
  constructor(
    private readonly native: NativeStoreObject,
    private readonly files: Pick<FileSurface, "open" | "release">,
  ) {}

  async write({ storageId, sha256, contentType }: FileMetadata): Promise<string | undefined> {
    const body = await this.files.open(sha256);
    if (body === undefined) return undefined;
    try {
      return (
        (await this.native.exportFile(storageId, body.op, body.size, contentType ?? null)) ??
        undefined
      );
    } finally {
      this.files.release(body.op);
    }
  }

  delete(url: string): void {
    this.native.releaseFile(url);
  }
}
