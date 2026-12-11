import type { BlobSurface, BlobUrlSurface, FileMetadata } from "./types";
import type { Reused } from "../../../../docs/spec/runtime/port.yaml";
import type { Local } from "../../../../docs/spec/files/reads.yaml";

/** {@link Reused} {@link Local} */
export class ObjectUrls implements BlobUrlSurface {
  constructor(private readonly blobs: Pick<BlobSurface, "read">) {}

  async write(file: FileMetadata): Promise<string | undefined> {
    if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return undefined;
    const blob = await this.blobs.read(file);
    return blob === undefined ? undefined : URL.createObjectURL(blob);
  }

  delete(url: string): void {
    if (typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
  }
}
