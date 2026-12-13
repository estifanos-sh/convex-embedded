import { owned } from "./file";
import type { Transfer } from "./call";
import type {
  BlobSurface,
  BlobUrlSurface,
  FileMetadata,
  FileSurface,
  TransferSurface,
  UploadBody,
} from "./types";
import { ObjectUrls } from "./urls";
import type { Chunked, Reused } from "../../../../docs/spec/runtime/port.yaml";
import type { Served } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Chunked} */
export class WebBlobs implements BlobSurface {
  readonly url: BlobUrlSurface;
  /** {@link Reused} {@link Served} */
  private readonly shared = new Map<string, { blob: WeakRef<Blob>; opened: boolean }>();
  /** {@link Reused} {@link Served} */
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

  async write({ op, chunk }: Transfer, body: UploadBody): Promise<void> {
    if (body instanceof Uint8Array) {
      for (let at = 0; at < body.byteLength; at += chunk) {
        await this.transfer.append(op, body.subarray(at, at + chunk));
      }
      return;
    }
    for (let at = 0; at < body.size; at += chunk) {
      const piece = new Uint8Array(await body.slice(at, at + chunk).arrayBuffer());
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

  /** {@link Chunked} */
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

/** {@link Chunked} */
interface Body {
  blob: Blob | undefined;
  opened: boolean;
}
