import type { BlobUrlSurface, FileMetadata, FileSurface } from "../storage/types";
import type { StoreHandle } from "./handle";
import type { Urls } from "../../../../docs/spec/runtime/hermes.yaml";

/** {@link Urls} */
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
