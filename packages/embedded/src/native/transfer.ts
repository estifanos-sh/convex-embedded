import type { Incoming, Outgoing, Transfer } from "../storage/transfer";
import type { StoreHandle } from "./handle";

/**
 * File transfers on iOS and Android: the module runs them natively (URLSession, OkHttp) on its own
 * store handle, reading an upload a chunk at a time and appending a download in the
 * pieces it receives, each by its operation, so no byte of a file reaches JavaScript. The core's cancel
 * aborts the native download (the core runs one at a time); an upload ends only by its answer.
 */
export class MobileTransfer implements Transfer {
  constructor(private readonly native: StoreHandle) {}

  upload(_store: unknown, upload: Outgoing): Promise<{ status: number; body: string }> {
    return this.native.upload(upload.uploadUrl, upload.contentType ?? null, upload.op, upload.size);
  }

  async download(
    _store: unknown,
    { op, url, chunk }: Incoming,
    signal: AbortSignal,
  ): Promise<number> {
    const abort = (): void => this.native.abortDownloads();
    if (signal.aborted) abort();
    else signal.addEventListener("abort", abort, { once: true });
    try {
      return await this.native.download(url, op, chunk);
    } finally {
      signal.removeEventListener("abort", abort);
    }
  }
}
