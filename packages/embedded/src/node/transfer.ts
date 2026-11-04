import type { ClientRequest, IncomingMessage } from "node:http";

import { EmbeddedError } from "../lib/error";
import {
  appendBody,
  chunks,
  type Incoming,
  type Outgoing,
  type Transfer,
} from "../storage/transfer";
import type { TransferSurface } from "../storage/types";

// docs/spec/runtime/thread.yaml, Start
const http = () => process.getBuiltinModule("node:http");
const https = () => process.getBuiltinModule("node:https");

/**
 * Node's and Bun's transfer. An upload posts with an explicit `Content-Length`, which turns off
 * chunked encoding (https://nodejs.org/api/http.html#httprequesturl-options-callback), and writes
 * each chunk only once the socket drained the last (https://nodejs.org/api/stream.html#event-drain);
 * a download streams `fetch`'s body (https://nodejs.org/api/globals.html#fetch).
 */
export class NodeTransfer implements Transfer {
  async upload(
    store: TransferSurface,
    { op, size, contentType, uploadUrl }: Outgoing,
  ): Promise<{ status: number; body: string }> {
    const url = new URL(uploadUrl);
    const client = url.protocol === "http:" ? http() : https();
    const request = client.request(url, {
      method: "POST",
      headers: {
        "content-length": String(size),
        ...(contentType === undefined ? {} : { "content-type": contentType }),
      },
    });
    const answered = NodeTransfer.response(request);
    try {
      for await (const piece of chunks(store, op, size)) {
        if (!request.write(piece))
          await process.getBuiltinModule("node:events").once(request, "drain");
      }
      request.end();
      const response = await answered;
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

  async download(store: TransferSurface, download: Incoming, signal: AbortSignal): Promise<number> {
    return await appendBody(store, download, await NodeTransfer.get(download.url, signal));
  }

  /** The `response` event's one argument, the listener attached before this returns. */
  private static async response(request: ClientRequest): Promise<IncomingMessage> {
    const [response]: unknown[] = await process
      .getBuiltinModule("node:events")
      .once(request, "response");
    if (response instanceof http().IncomingMessage) return response;
    throw new EmbeddedError("EMBEDDED_REPLICATION", "a request answered no response");
  }

  /**
   * A GET that follows redirects through `http`, which sets no timeout of its own; Node's `fetch`
   * ends a connect after 10 s and a silent response after 300 s (undici's defaults), which
   * would decide a download's end instead of its answer or the core's cancel.
   */
  private static async get(url: string, signal: AbortSignal, hops = 0): Promise<Response> {
    const target = new URL(url);
    const client = target.protocol === "http:" ? http() : https();
    const request = client.get(target, { signal });
    let response: IncomingMessage;
    try {
      response = await NodeTransfer.response(request);
    } catch (cause) {
      if (cause instanceof EmbeddedError) throw cause;
      throw new EmbeddedError("EMBEDDED_REPLICATION", "download GET failed", { cause });
    }
    const status = response.statusCode ?? 0;
    const location = response.headers.location;
    if (status >= 300 && status < 400 && location !== undefined && hops < 20) {
      response.destroy();
      return await NodeTransfer.get(new URL(location, target).href, signal, hops + 1);
    }
    const chunks = response[Symbol.asyncIterator]();
    const body = new ReadableStream<Uint8Array>({
      pull: async (controller) => {
        const next = await chunks.next();
        if (next.done === true) controller.close();
        else controller.enqueue(next.value);
      },
      cancel: () => {
        response.destroy();
      },
    });
    return new Response(status === 204 || status === 205 || status === 304 ? null : body, {
      status,
    });
  }
}
