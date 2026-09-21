/// <reference lib="dom" />

import type { EmbeddedClient } from "./client";
import { errorMessage } from "../lib/error";
import { UploadToken } from "./upload-token";

/**
 * A fetch-compatible function that handles local Convex Embedded upload URLs.
 *
 * @remarks Requests outside the embedded upload path are forwarded with their original input and
 * init arguments.
 */
export type ConvexEmbeddedUploadFetch = (
  input: RequestInfo | URL,
  init?: RequestInit,
) => Promise<Response>;

/**
 * Options for {@link UploadFetch}.
 *
 * @remarks Provide `fetch` when forwarded requests must use an application-specific transport.
 */
export interface ConvexEmbeddedUploadFetchOptions {
  fetch?: typeof globalThis.fetch;
}

/**
 * The application's transport boundary for uploads: a local upload URL is fulfilled through the
 * client, every other request is forwarded to the configured fetch implementation.
 *
 * @remarks `fetch` is bound to its instance, so hand it to any API that takes a fetch function. It
 * never throws for a recognized upload request; a failure is encoded as an HTTP response.
 */
export class UploadFetch {
  private readonly forward: typeof globalThis.fetch;

  /**
   * @param client The open client that resolves local upload URLs.
   * @param options An optional fetch implementation for forwarded requests.
   */
  constructor(
    private readonly client: EmbeddedClient,
    options: ConvexEmbeddedUploadFetchOptions = {},
  ) {
    this.forward = options.fetch ?? globalThis.fetch.bind(globalThis);
  }

  readonly fetch: ConvexEmbeddedUploadFetch = async (input, init) => {
    if (UploadToken.decode(input) === undefined) return this.forward(input, init);
    const request = new Request(input, init);
    if (UploadToken.decode(request.url) === undefined) return this.forward(input, init);
    if (request.method.toUpperCase() !== "POST") {
      return json({ error: "Embedded upload URLs only accept POST." }, 405);
    }
    try {
      const contentType = request.headers.get("content-type") ?? "";
      const blob = new Blob([await request.arrayBuffer()], {
        type: contentType || undefined,
      });
      return json(await this.client.upload(request.url, blob), 200);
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
