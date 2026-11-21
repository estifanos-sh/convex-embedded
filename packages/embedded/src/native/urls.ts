import type { BlobUrlSurface, FileMetadata, FileSurface } from "../storage/types";
import type { StoreHandle } from "./handle";

/**
 * A file's local URL on iOS and Android, which have no object URLs: a `file://` URL of a copy the
 * module writes from the store into the store's own cache directory, which `<Image>` and the
 * media players take as they take any local file. Giving it up removes the copy; closing the
 * store removes them all, and a process removes what an earlier one left.
 */
export class MobileUrls implements BlobUrlSurface {
  constructor(
    private readonly native: StoreHandle,
    private readonly files: Pick<FileSurface, "open" | "release">,
  ) {}

  async write({ storageId, contentType }: FileMetadata): Promise<string | undefined> {
    const body = await this.files.open(storageId);
    if (body === undefined) return undefined;
    try {
      return (
        (await this.native.exportFile(
          storageId,
          body.op,
          body.size,
          body.contentType ?? contentType ?? null,
        )) ?? undefined
      );
    } finally {
      this.files.release(body.op);
    }
  }

  delete(url: string): void {
    this.native.releaseFile(url);
  }
}
