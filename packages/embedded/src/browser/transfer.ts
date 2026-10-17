import { EmbeddedError } from "../lib/error";
import {
  appendBody,
  gather,
  type Incoming,
  type Outgoing,
  type Transfer,
} from "../storage/transfer";
import type { FileSurface } from "../storage/types";

/**
 * The browser's transfer. An upload posts a Blob built of one Blob a chunk (`gather`), where a
 * streamed request body needs half-duplex HTTP/2 that Chromium alone serves
 * (https://developer.chrome.com/docs/capabilities/web-apis/fetch-streaming-requests). A download
 * streams `response.body` into its stage.
 */
export class BrowserTransfer implements Transfer {
  async upload(
    file: Pick<FileSurface, "chunk">,
    upload: Outgoing,
    signal: AbortSignal,
  ): Promise<{ status: number; body: string }> {
    const body = await gather(file, upload, signal);
    try {
      const response = await fetch(upload.uploadUrl, {
        body,
        headers:
          upload.contentType === undefined ? undefined : { "content-type": upload.contentType },
        method: "POST",
        signal,
      });
      return { status: response.status, body: await response.text() };
    } catch (cause) {
      throw new EmbeddedError("EMBEDDED_REPLICATION", "upload POST failed", { cause });
    }
  }

  async download(
    file: Pick<FileSurface, "append">,
    download: Incoming,
    signal: AbortSignal,
  ): Promise<number> {
    try {
      return await appendBody(file, download, await fetch(download.url, { signal }));
    } catch (cause) {
      if (cause instanceof EmbeddedError) throw cause;
      throw new EmbeddedError("EMBEDDED_REPLICATION", "download GET failed", { cause });
    }
  }
}
