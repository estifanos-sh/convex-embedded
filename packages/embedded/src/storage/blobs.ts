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
   * reading the file again. It keeps no Blob alive; its holders, an object URL among them, do. A
   * sealed file's Blob holds its opened bytes under the type its envelope holds, and no other
   * file holds its envelope (docs/spec/fields/sealed.yaml, Served).
   */
  private readonly shared = new Map<string, { blob: WeakRef<Blob>; opened: boolean }>();
  /** The read under way for each content, which every read of it awaits, so it is read once. */
  private readonly reading = new Map<string, Promise<Body | undefined>>();
  private readonly collected = new FinalizationRegistry<string>((sha256) => {
    if (this.shared.get(sha256)?.blob.deref() === undefined) this.shared.delete(sha256);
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

  async read({ storageId, sha256, contentType }: FileMetadata): Promise<Blob | undefined> {
    const held = this.shared.get(sha256);
    let body: Body | undefined =
      held === undefined ? undefined : { blob: held.blob.deref(), opened: held.opened };
    if (body?.blob === undefined) {
      let reading = this.reading.get(sha256);
      if (reading === undefined) {
        reading = this.body(storageId).finally(() => this.reading.delete(sha256));
        this.reading.set(sha256, reading);
      }
      body = await reading;
    }
    const blob = body?.blob;
    if (body === undefined || blob === undefined) return undefined;
    if (body.opened) return this.share(sha256, blob, true);
    const type = (contentType ?? "").toLowerCase();
    return this.share(sha256, blob.type === type ? blob : blob.slice(0, blob.size, type), false);
  }

  private share(sha256: string, blob: Blob, opened: boolean): Blob {
    if (this.shared.get(sha256)?.blob.deref() !== blob) {
      this.shared.set(sha256, { blob: new WeakRef(blob), opened });
      this.collected.register(blob, sha256);
    }
    return blob;
  }

  /**
   * The bytes of the file `storageId` names, read a chunk a call, a sealed file's opened, or
   * `undefined` once the store holds none.
   */
  private async body(storageId: string): Promise<Body | undefined> {
    const body = await this.file.open(storageId);
    if (body === undefined) return undefined;
    try {
      const parts: Blob[] = [];
      for (let at = 0, index = 0; at < body.size; at += body.chunk, index += 1) {
        const piece = await this.transfer.chunk(body.op, index);
        if (piece === undefined) return undefined;
        parts.push(new Blob([owned(piece)]));
      }
      const { contentType } = body;
      return contentType === undefined
        ? { blob: new Blob(parts), opened: false }
        : { blob: new Blob(parts, { type: contentType }), opened: true };
    } finally {
      this.file.release(body.op);
    }
  }
}

/** A read's Blob, and whether it holds a sealed file's opened bytes. */
interface Body {
  blob: Blob | undefined;
  opened: boolean;
}
