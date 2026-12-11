import { EmbeddedError } from "../lib/error";
import {
  appendBody,
  gather,
  type Inbound,
  type Outbound,
  type Transfer,
} from "../storage/transfer";
import type { TransferSurface } from "../storage/types";
import type { Uploaded } from "../../../../docs/spec/runtime/browser.yaml";

/** {@link Uploaded} */
export class BrowserTransfer implements Transfer {
  async upload(
    store: TransferSurface,
    upload: Outbound,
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

  async download(store: TransferSurface, download: Inbound, signal: AbortSignal): Promise<number> {
    try {
      return await appendBody(store, download, await fetch(download.url, { signal }));
    } catch (cause) {
      if (cause instanceof EmbeddedError) throw cause;
      throw new EmbeddedError("EMBEDDED_REPLICATION", "download GET failed", { cause });
    }
  }
}
