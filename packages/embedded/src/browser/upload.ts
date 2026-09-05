/// <reference lib="dom" />

import { EmbeddedClient } from "../runtime/client";
import { EMBEDDED_UPLOAD_PATH } from "../runtime/upload";
import { errorMessage } from "../lib/error";

export { EMBEDDED_UPLOAD_PATH };

export type ConvexEmbeddedUploadFetch = (
  input: RequestInfo | URL,
  init?: RequestInit,
) => Promise<Response>;

export interface ConvexEmbeddedUploadFetchOptions {
  fetch?: typeof globalThis.fetch;
}

export function createConvexEmbeddedUploadFetch(
  client: EmbeddedClient,
  options: ConvexEmbeddedUploadFetchOptions = {},
): ConvexEmbeddedUploadFetch {
  const nativeFetch = options.fetch ?? globalThis.fetch.bind(globalThis);
  return async (input, init) => {
    if (!isEmbeddedUpload(input)) return nativeFetch(input, init);
    const request = new Request(input, init);
    if (!isEmbeddedUpload(request.url)) return nativeFetch(input, init);
    if (request.method.toUpperCase() !== "POST") {
      return json({ error: "Embedded upload URLs only accept POST." }, 405);
    }
    try {
      const contentType = request.headers.get("content-type") ?? "";
      const blob = new Blob([await request.arrayBuffer()], {
        type: contentType || undefined,
      });
      const result = await (
        client as unknown as {
          handleUploadUrl(url: string, blob: Blob): Promise<{ storageId: string }>;
        }
      ).handleUploadUrl(request.url, blob);
      return json(result, 200);
    } catch (error) {
      return json({ error: errorMessage(error) }, 404);
    }
  };
}

function isEmbeddedUpload(input: RequestInfo | URL): boolean {
  const url = typeof input === "string" || input instanceof URL ? input.toString() : input.url;
  try {
    return new URL(url, globalThis.location?.origin).pathname.startsWith(EMBEDDED_UPLOAD_PATH);
  } catch {
    return false;
  }
}

function json(value: unknown, status: number): Response {
  return new Response(JSON.stringify(value), {
    headers: { "content-type": "application/json" },
    status,
  });
}
