import type { NativeBlob } from "./call";
import { owned } from "./file";
import type { BlobUrlSurface } from "./types";

/**
 * A file's local URL where the platform has object URLs (the browser, Node, Bun): a `blob:` URL
 * over a Blob of the store's bytes, which keeps that Blob until it is revoked (File API,
 * `URL.revokeObjectURL`).
 */
export class ObjectUrls implements BlobUrlSurface {
  constructor(private readonly blob: NativeBlob) {}

  async write(key: string, contentType: string | undefined): Promise<string | undefined> {
    if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return undefined;
    const bytes = await this.blob.read(key);
    if (!bytes) return undefined;
    return URL.createObjectURL(new Blob([owned(bytes)], { type: contentType }));
  }

  delete(url: string): void {
    if (typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
  }
}
