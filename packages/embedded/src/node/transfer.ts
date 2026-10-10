import { once } from "node:events";
import http from "node:http";
import https from "node:https";

import { EmbeddedError } from "../lib/error";
import {
  appendBody,
  chunks,
  type Incoming,
  type Outgoing,
  type Transfer,
} from "../storage/transfer";
import type { FileSurface } from "../storage/types";

/**
 * Node's and Bun's transfer. An upload posts with an explicit `Content-Length`, which turns off
 * chunked encoding (https://nodejs.org/api/http.html#httprequesturl-options-callback), and writes
 * each chunk only once the socket drained the last (https://nodejs.org/api/stream.html#event-drain);
 * a download streams `fetch`'s body (https://nodejs.org/api/globals.html#fetch).
 */
export class NodeTransfer implements Transfer {
  async upload(
    file: Pick<FileSurface, "chunk">,
    { content, size, contentType, uploadUrl }: Outgoing,
    signal: AbortSignal,
  ): Promise<{ status: number; body: string }> {
    const url = new URL(uploadUrl);
    const client = url.protocol === "http:" ? http : https;
    const request = client.request(url, {
      method: "POST",
      headers: {
        "content-length": String(size),
        ...(contentType === undefined ? {} : { "content-type": contentType }),
      },
      signal,
    });
    const answered = once(request, "response") as Promise<[http.IncomingMessage]>;
    try {
      for await (const piece of chunks(file, content, size, signal)) {
        if (!request.write(piece)) await once(request, "drain", { signal });
      }
      request.end();
      const [response] = await answered;
      response.setEncoding("utf8");
      let body = "";
      for await (const text of response) body += String(text);
      return { status: response.statusCode ?? 0, body };
    } catch (cause) {
      request.destroy();
      if (cause instanceof EmbeddedError) throw cause;
      throw new EmbeddedError("EMBEDDED_REPLICATION", "upload POST failed", { cause });
    }
  }

  async download(
    file: Pick<FileSurface, "append">,
    download: Incoming,
    signal: AbortSignal,
  ): Promise<number> {
    return await appendBody(file, download, await fetch(download.url, { signal }));
  }
}
