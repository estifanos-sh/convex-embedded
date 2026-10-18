import { EmbeddedError } from "../lib/error";
import {
  appendBody,
  gather,
  type Incoming,
  type Outgoing,
  type Transfer,
} from "../storage/transfer";
import type { TransferSurface } from "../storage/types";

/**
 * The browser's transfer. An upload posts a Blob built of one Blob a chunk (`gather`), where a
 * streamed request body needs half-duplex HTTP/2 that Chromium alone serves
 * (https://developer.chrome.com/docs/capabilities/web-apis/fetch-streaming-requests). A download
 * streams `response.body` into its stage.
 */
export class BrowserTransfer implements Transfer {
  async upload(
    store: TransferSurface,
    upload: Outgoing,
  ): Promise<{ status: number; body: string }> {
    const body = await gather(store, upload);
    try {
      const response = await fetch(upload.uploadUrl, {
        body,
        headers:
          upload.contentType === undefined ? undefined : { "content-type": upload.contentType },
        method: "POST",
      });
      return { status: response.status, body: await response.text() };
    } catch (cause) {
      throw new EmbeddedError("EMBEDDED_REPLICATION", "upload POST failed", { cause });
    }
  }

  async download(store: TransferSurface, download: Incoming, signal: AbortSignal): Promise<number> {
    try {
      return await appendBody(store, download, await fetch(download.url, { signal }));
    } catch (cause) {
      if (cause instanceof EmbeddedError) throw cause;
      throw new EmbeddedError("EMBEDDED_REPLICATION", "download GET failed", { cause });
    }
  }
}
