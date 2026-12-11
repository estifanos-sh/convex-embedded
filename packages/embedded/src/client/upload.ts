/// <reference lib="dom" />

import type { EmbeddedClient } from "./client";
import { errorMessage } from "../lib/error";
import { handle } from "./handle";
import { UploadToken } from "./upload-token";
import type { Uploaded } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Uploaded} */
export type ConvexEmbeddedUploadFetch = (
  input: RequestInfo | URL,
  init?: RequestInit,
) => Promise<Response>;

/** {@link Uploaded} */
export class UploadFetch {
  private readonly forward = globalThis.fetch.bind(globalThis);

  /** {@link Uploaded} */
  constructor(private readonly client: EmbeddedClient) {}

  /** {@link Uploaded} */
  readonly fetch: ConvexEmbeddedUploadFetch = async (input, init) => {
    if (UploadToken.decode(input) === undefined) return this.forward(input, init);
    const method = init?.method ?? (input instanceof Request ? input.method : "GET");
    if (method.toUpperCase() !== "POST") {
      return json({ error: "Embedded upload URLs only accept POST." }, 405);
    }
    try {
      const request = new Request(input, init);
      const contentType = request.headers.get("content-type") ?? "";
      // docs/spec/runtime/client.yaml, Uploaded
      const body = init?.body instanceof Blob ? init.body : await request.blob();
      const blob = new Blob([body], { type: contentType || undefined });
      return json(await this.client[handle].upload(request.url, blob), 200);
    } catch (error) {
      return json({ error: errorMessage(error) }, 404);
    }
  };
}

function json(value: unknown, status: number): Response {
  return new Response(JSON.stringify(value), {
    headers: { "content-type": "application/json" },
    status,
  });
}
