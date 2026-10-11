import { owned } from "./file";
import type { BlobSurface, BlobUrlSurface, FileStage, FileSurface } from "./types";
import { ObjectUrls } from "./urls";

/**
 * Blobs as the File API gives them (the browser, Node, Bun): a stored Blob is read a slice at a
 * time, and a read builds one Blob a chunk, each read as its own store call, so no call and no
 * buffer holds more than a chunk; a Blob built of Blobs shares their bytes rather than copying
 * them.
 */
export class WebBlobs implements BlobSurface {
  readonly url: BlobUrlSurface;

  constructor(private readonly file: FileSurface) {
    this.url = new ObjectUrls(this);
  }

  async write({ stage, chunk }: FileStage, blob: Blob): Promise<void> {
    for (let at = 0; at < blob.size; at += chunk) {
      const piece = new Uint8Array(await blob.slice(at, at + chunk).arrayBuffer());
      await this.file.append(stage, piece);
    }
  }

  async read(key: string, contentType: string | undefined): Promise<Blob | undefined> {
    const metadata = await this.file.read(key);
    const body = metadata === undefined ? undefined : await this.file.body(metadata.sha256);
    if (body === undefined) return undefined;
    const parts: Blob[] = [];
    for (let at = 0, index = 0; at < body.size; at += body.chunk, index += 1) {
      const piece = await this.file.chunk(body.content, index);
      if (piece === undefined) return undefined;
      parts.push(new Blob([owned(piece)]));
    }
    return new Blob(parts, { type: contentType });
  }
}
