import { EmbeddedInvariantError } from "../lib/error";
import { number, record, text } from "../lib/record";
import type { Spec } from "../../specs/NativeConvexEmbedded";

export type BlobAnswer = { blobId: string; size: number } | { refused: string } | null;

/** One open store of the native module, named to it by the number `open` answered. */
export class StoreHandle {
  constructor(
    private readonly native: Spec,
    readonly id: number,
  ) {}

  async call(request: Uint8Array): Promise<Uint8Array> {
    const reply = await this.native.call(this.id, request);
    if (!(reply instanceof ArrayBuffer))
      throw new EmbeddedInvariantError("the module replied no bytes");
    return new Uint8Array(reply);
  }

  /**
   * Opens the replication client's socket `id`, resolving once it is open; the module hands each
   * frame it reads to the client itself, reading the next only once the client took it.
   */
  socketOpen(id: number, url: string, headers: Record<string, string>): Promise<void> {
    return this.native.socketOpen(this.id, id, url, headers);
  }

  /** Resolves with why the socket `id` ended, once it has. */
  socketGone(id: number): Promise<string> {
    return this.native.socketGone(this.id, id);
  }

  socketSend(id: number, message: string): void {
    this.native.socketSend(this.id, id, message);
  }

  socketClose(id: number, code: number, reason: string): void {
    this.native.socketClose(this.id, id, code, reason);
  }

  /**
   * Writes the `size` bytes the transfer `op` reads, the file `key` names, to a file of the
   * store's own cache directory, answering its `file://` URL, or `null` when the store no longer
   * holds them all.
   */
  exportFile(
    key: string,
    op: number,
    size: number,
    contentType: string | null,
  ): Promise<string | null> {
    return this.native.exportFile(this.id, key, op, size, contentType);
  }

  /** Removes a file `exportFile` wrote. */
  releaseFile(url: string): void {
    this.native.releaseFile(this.id, url);
  }

  /**
   * Appends the `size` bytes at `offset` of React Native's blob `blobId` to the stage the
   * transfer `op` fills, read in place from its blob module in pieces of `chunk` bytes, the last
   * one shorter.
   */
  importBlob(
    blobId: string,
    offset: number,
    size: number,
    op: number,
    chunk: number,
  ): Promise<void> {
    return this.native.importBlob(this.id, blobId, offset, size, op, chunk);
  }

  /**
   * Hands React Native's blob module the `size` bytes the transfer `op` reads, the file `key`
   * names, answering the blob's id and size, or `null` when the store no longer holds them all.
   * Android answers `refused` with the refusal's text instead when the Java heap cannot hold the
   * file's bytes.
   */
  async exportBlob(key: string, op: number, size: number): Promise<BlobAnswer> {
    const answer = record(await this.native.exportBlob(this.id, key, op, size));
    if (answer === undefined) return null;
    const refused = text(answer.refused);
    if (refused !== undefined) return { refused };
    const blobId = text(answer.blobId);
    const length = number(answer.size);
    if (blobId === undefined || length === undefined)
      throw new EmbeddedInvariantError("the module answered an unreadable blob");
    return { blobId, size: length };
  }

  /**
   * POSTs the `size` bytes the POST `op` sends to `uploadUrl`, read a chunk at a time, answering
   * the response's status and body. Nothing but its answer ends it.
   */
  async upload(
    uploadUrl: string,
    contentType: string | null,
    op: number,
    size: number,
  ): Promise<{ status: number; body: string }> {
    const answer = record(await this.native.upload(this.id, uploadUrl, contentType, op, size));
    const status = number(answer?.status);
    const body = text(answer?.body);
    if (status === undefined || body === undefined)
      throw new EmbeddedInvariantError("the module answered an unreadable upload");
    return { status, body };
  }

  /**
   * Appends the body `url` answers to the stage the read `op` fills in pieces of exactly `chunk`
   * bytes, the last one shorter, as it arrives; answers the status.
   */
  download(url: string, op: number, chunk: number): Promise<number> {
    return this.native.download(this.id, url, op, chunk);
  }

  /** Cancels every download in flight. */
  abortDownloads(): void {
    this.native.abortDownloads(this.id);
  }

  close(): Promise<void> {
    return this.native.close(this.id);
  }
}
