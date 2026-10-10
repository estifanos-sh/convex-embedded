import { fileBlob } from "./file";
import type { BlobUrlSurface, FileSurface } from "./types";

/**
 * A file's local URL where the platform has object URLs (the browser, Node, Bun): a `blob:` URL
 * over a Blob of the store's bytes, which keeps that Blob until it is revoked (File API,
 * `URL.revokeObjectURL`).
 */
export class ObjectUrls implements BlobUrlSurface {
  constructor(private readonly file: FileSurface) {}

  async write(key: string, contentType: string | undefined): Promise<string | undefined> {
    if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return undefined;
    const metadata = await this.file.read(key);
    if (metadata === undefined) return undefined;
    const blob = await fileBlob(this.file, metadata.sha256, contentType);
    return blob === undefined ? undefined : URL.createObjectURL(blob);
  }

  delete(url: string): void {
    if (typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
  }
}
