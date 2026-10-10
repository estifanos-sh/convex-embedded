/// <reference lib="dom" />

import type { EmbeddedClient } from "./client";
import { errorMessage } from "../lib/error";
import { handle } from "./handle";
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
 * The application's transport boundary for uploads: a local upload URL is fulfilled through the
 * client, every other request is forwarded to the global fetch.
 *
 * @remarks `fetch` is bound to its instance, so hand it to any API that takes a fetch function. It
 * never throws for a recognized upload request; a failure is encoded as an HTTP response.
 */
export class UploadFetch {
  private readonly forward = globalThis.fetch.bind(globalThis);

  /** @param client The open client that resolves local upload URLs. */
  constructor(private readonly client: EmbeddedClient) {}

  readonly fetch: ConvexEmbeddedUploadFetch = async (input, init) => {
    if (UploadToken.decode(input) === undefined) return this.forward(input, init);
    const request = new Request(input, init);
    if (request.method.toUpperCase() !== "POST") {
      return json({ error: "Embedded upload URLs only accept POST." }, 405);
    }
    try {
      const contentType = request.headers.get("content-type") ?? "";
      // A Blob body is taken as it is, never read into memory; a Blob built of a Blob shares its
      // bytes, where one built of an ArrayBuffer copies them.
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
