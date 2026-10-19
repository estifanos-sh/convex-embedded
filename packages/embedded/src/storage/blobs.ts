import { owned } from "./file";
import type { Transfer } from "./call";
import type {
  BlobSurface,
  BlobUrlSurface,
  FileMetadata,
  FileSurface,
  TransferSurface,
} from "./types";
import { ObjectUrls } from "./urls";

/**
 * Blobs as the File API gives them (the browser, Node, Bun): a stored Blob is read a slice at a
 * time, and a read builds one Blob a chunk, each read as its own store call, so no call and no
 * buffer holds more than a chunk; a Blob built of Blobs shares their bytes rather than copying
 * them.
 */
export class WebBlobs implements BlobSurface {
  readonly url: BlobUrlSurface;
  /**
   * The Blob a read last handed out for each content, by its digest, whose bytes never change: a
   * read while it lives hands it out again, or a slice of it under another type, instead of
   * reading the file again. It keeps no Blob alive; its holders, an object URL among them, do.
   */
  private readonly shared = new Map<string, WeakRef<Blob>>();
  /** The read under way for each content, which every read of it awaits, so it is read once. */
  private readonly reading = new Map<string, Promise<Blob | undefined>>();
  private readonly collected = new FinalizationRegistry<string>((sha256) => {
    if (this.shared.get(sha256)?.deref() === undefined) this.shared.delete(sha256);
  });

  constructor(
    private readonly file: FileSurface,
    private readonly transfer: TransferSurface,
  ) {
    this.url = new ObjectUrls(this);
  }

  async write({ op, chunk }: Transfer, blob: Blob): Promise<void> {
    for (let at = 0; at < blob.size; at += chunk) {
      const piece = new Uint8Array(await blob.slice(at, at + chunk).arrayBuffer());
      await this.transfer.append(op, piece);
    }
  }

  async read({ sha256, contentType }: FileMetadata): Promise<Blob | undefined> {
    let blob = this.shared.get(sha256)?.deref();
    if (blob === undefined) {
      let reading = this.reading.get(sha256);
      if (reading === undefined) {
        reading = this.body(sha256).finally(() => this.reading.delete(sha256));
        this.reading.set(sha256, reading);
      }
      blob = await reading;
      if (blob === undefined) return undefined;
    }
    const type = (contentType ?? "").toLowerCase();
    return this.share(sha256, blob.type === type ? blob : blob.slice(0, blob.size, type));
  }

  private share(sha256: string, blob: Blob): Blob {
    if (this.shared.get(sha256)?.deref() !== blob) {
      this.shared.set(sha256, new WeakRef(blob));
      this.collected.register(blob, sha256);
    }
    return blob;
  }

  /** The bytes `sha256` names, read a chunk a call, or `undefined` once the store holds none. */
  private async body(sha256: string): Promise<Blob | undefined> {
    const body = await this.file.open(sha256);
    if (body === undefined) return undefined;
    try {
      const parts: Blob[] = [];
      for (let at = 0, index = 0; at < body.size; at += body.chunk, index += 1) {
        const piece = await this.transfer.chunk(body.op, index);
        if (piece === undefined) return undefined;
        parts.push(new Blob([owned(piece)]));
      }
      return new Blob(parts);
    } finally {
      this.file.release(body.op);
    }
  }
}
