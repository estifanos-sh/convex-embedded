import type { Incoming, Outgoing, Transfer } from "../storage/transfer";
import type { NativeStoreObject } from "./runtime";

/**
 * File transfers on iOS and Android: the module runs them natively (URLSession, OkHttp) on its own
 * store handle, reading an upload a chunk at a time and appending a download in chunk-sized
 * pieces, so no byte of a file reaches JavaScript. The socket's signal cancels every one in
 * flight.
 */
export class ExpoTransfer implements Transfer {
  constructor(private readonly native: NativeStoreObject) {}

  upload(
    _file: unknown,
    upload: Outgoing,
    signal: AbortSignal,
  ): Promise<{ status: number; body: string }> {
    this.watch(signal);
    return this.native.upload(
      upload.uploadUrl,
      upload.contentType ?? null,
      upload.content,
      upload.size,
    );
  }

  download(_file: unknown, { url, stage, chunk }: Incoming, signal: AbortSignal): Promise<number> {
    this.watch(signal);
    return this.native.download(url, stage, chunk);
  }

  private watch(signal: AbortSignal): void {
    if (signal.aborted) this.native.abortTransfers();
    else signal.addEventListener("abort", () => this.native.abortTransfers(), { once: true });
  }
}
