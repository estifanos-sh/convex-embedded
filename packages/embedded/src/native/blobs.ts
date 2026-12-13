import BlobManager from "react-native/Libraries/Blob/BlobManager";
import { has } from "react-native/Libraries/Blob/BlobRegistry";
import { EmbeddedInadmissibleError, EmbeddedInvalidArgumentError } from "../lib/error";
import { number, record, text } from "../lib/record";
import { getWallTime } from "../lib/time";
import { CallPort, type NativeTransfer, type Transfer } from "../storage/call";
import { CoreFiles } from "../storage/files";
import type { BlobSurface, FileMetadata, UploadBody } from "../storage/types";
import type { StoreHandle } from "./handle";
import { MobileUrls } from "./urls";
import type { Read, Viewed } from "../../../../docs/spec/runtime/hermes.yaml";

/** {@link Viewed} */
export class MobileBlobs implements BlobSurface {
  readonly url: MobileUrls;
  /** {@link Viewed} */
  private readonly reading = new Set<Blob>();
  /** {@link Read} */
  private readonly held = new Map<string, Held>();
  /** {@link Read} */
  private readonly exporting = new Map<string, Promise<ExportedBlob>>();

  private readonly files: CoreFiles;
  private readonly transfer: NativeTransfer;

  constructor(private readonly native: StoreHandle) {
    this.files = new CoreFiles(native.client);
    this.transfer = new CallPort(native).transfer();
    this.url = new MobileUrls(native, this.files);
  }

  async write({ op, chunk }: Transfer, body: UploadBody): Promise<void> {
    if (body instanceof Uint8Array) {
      for (let at = 0; at < body.byteLength; at += chunk) {
        await this.transfer.append(op, body.subarray(at, at + chunk));
      }
      return;
    }
    const data = record(record(body)?.data);
    const blobId = text(data?.blobId);
    const offset = number(data?.offset);
    if (blobId === undefined || offset === undefined)
      throw new EmbeddedInvalidArgumentError(
        "ctx.storage.store takes a React Native Blob on iOS and Android.",
      );
    this.reading.add(body);
    try {
      await this.native.importBlob(blobId, offset, body.size, op, chunk);
    } finally {
      this.reading.delete(body);
    }
  }

  async read({ storageId: key, contentType }: FileMetadata): Promise<Blob | undefined> {
    const type = contentType ?? "";
    const shared = this.share(key, type);
    if (shared !== undefined) return shared;
    let exporting = this.exporting.get(key);
    if (exporting === undefined) {
      exporting = this.export(key).finally(() => this.exporting.delete(key));
      this.exporting.set(key, exporting);
    }
    const exported = await exporting;
    if (exported === null) {
      this.held.delete(key);
      return undefined;
    }
    if ("refused" in exported)
      throw new EmbeddedInadmissibleError("limitExceeded", { message: exported.refused });
    const resolved = exported.contentType ?? type;
    const again = this.share(key, resolved, exported.blobId);
    if (again !== undefined) return again;
    const blob = BlobManager.createFromOptions({
      blobId: exported.blobId,
      offset: 0,
      size: exported.size,
      type: resolved,
      lastModified: getWallTime(),
    });
    const made = record(record(record(blob)?.data)?.__collector);
    if (made !== undefined)
      this.held.set(key, {
        blobId: exported.blobId,
        size: exported.size,
        contentType: exported.contentType,
        collector: new WeakRef(made),
      });
    return blob;
  }

  private async export(key: string): Promise<ExportedBlob> {
    const body = await this.files.open(key);
    if (body === undefined) return null;
    try {
      const answer = await this.native.exportBlob(key, body.op, body.size);
      if (answer === null || "refused" in answer) return answer;
      return body.contentType === undefined ? answer : { ...answer, contentType: body.contentType };
    } finally {
      this.files.release(body.op);
    }
  }

  /** {@link Read} */
  private share(key: string, type: string, blobId?: string): Blob | undefined {
    const held = this.held.get(key);
    const collector = held?.collector.deref();
    if (
      held === undefined ||
      collector === undefined ||
      has(held.blobId) === false ||
      (blobId !== undefined && held.blobId !== blobId)
    )
      return undefined;
    return BlobManager.createFromOptions({
      blobId: held.blobId,
      offset: 0,
      size: held.size,
      type: held.contentType ?? type,
      lastModified: getWallTime(),
      __collector: collector,
    });
  }
}

type ExportedBlob =
  | { readonly blobId: string; readonly size: number; readonly contentType?: string }
  | { readonly refused: string }
  | null;

/** {@link Read} */
interface Held {
  readonly blobId: string;
  readonly size: number;
  readonly contentType: string | undefined;
  readonly collector: WeakRef<object>;
}
