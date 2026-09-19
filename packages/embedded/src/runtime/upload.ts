/// <reference lib="dom" />

import type { EmbeddedClient } from "./client";
import { errorMessage } from "../lib/error";
import { record, text } from "../lib/record";

/**
 * The local URL path intercepted by {@link createConvexEmbeddedUploadFetch}.
 *
 * @remarks Requests below this path are fulfilled by the client-side upload bridge rather than
 * forwarded to the network.
 */
export const EMBEDDED_UPLOAD_PATH = "/__convex_embedded/upload/";

// Each client registers its upload here, so the fetch wrapper reaches it without the method
// joining the public class surface.
export const uploads = new WeakMap<
  EmbeddedClient,
  (url: string, blob: Blob) => Promise<{ storageId: string }>
>();

/**
 * A fetch-compatible function that handles local Convex Embedded upload URLs.
 *
 * @remarks Requests outside {@link EMBEDDED_UPLOAD_PATH} are forwarded with their original input
 * and init arguments.
 */
export type ConvexEmbeddedUploadFetch = (
  input: RequestInfo | URL,
  init?: RequestInit,
) => Promise<Response>;

/**
 * Options for {@link createConvexEmbeddedUploadFetch}.
 *
 * @remarks Provide `fetch` when forwarded requests must use an application-specific transport.
 */
export interface ConvexEmbeddedUploadFetchOptions {
  fetch?: typeof globalThis.fetch;
}

/**
 * Creates a fetch wrapper that fulfills local upload URLs through `client` and forwards every
 * other request to the configured fetch implementation.
 *
 * @param client The open client that resolves local upload URLs.
 * @param options An optional fetch implementation for forwarded requests.
 * @returns A fetch-compatible function suitable for the application's transport boundary.
 * @throws Never throws for a recognized upload request; failures are encoded as an HTTP response.
 */
export function createConvexEmbeddedUploadFetch(
  client: EmbeddedClient,
  options: ConvexEmbeddedUploadFetchOptions = {},
): ConvexEmbeddedUploadFetch {
  const upload = uploads.get(client);
  if (upload === undefined) throw new Error("This client does not handle embedded uploads.");
  const nativeFetch = options.fetch ?? globalThis.fetch.bind(globalThis);
  return async (input, init) => {
    if (uploadPath(input) === undefined) return nativeFetch(input, init);
    const request = new Request(input, init);
    if (uploadPath(request.url) === undefined) return nativeFetch(input, init);
    if (request.method.toUpperCase() !== "POST") {
      return json({ error: "Embedded upload URLs only accept POST." }, 405);
    }
    try {
      const contentType = request.headers.get("content-type") ?? "";
      const blob = new Blob([await request.arrayBuffer()], {
        type: contentType || undefined,
      });
      return json(await upload(request.url, blob), 200);
    } catch (error) {
      return json({ error: errorMessage(error) }, 404);
    }
  };
}

// A page's own origin; a worker or Node has no location and gets a placeholder host.
function origin(): string {
  return text(record(record(globalThis)?.location)?.origin) ?? "http://convex-embedded.local";
}

/** @internal */
export function createUploadUrl(token: string): string {
  return `${origin()}${EMBEDDED_UPLOAD_PATH}${encodeURIComponent(token)}`;
}

/** @internal */
export function readUploadToken(url: string): string | undefined {
  let parsed: URL;
  try {
    parsed = new URL(url, origin());
  } catch {
    return undefined;
  }
  if (!parsed.pathname.startsWith(EMBEDDED_UPLOAD_PATH)) return undefined;
  return decodeURIComponent(parsed.pathname.slice(EMBEDDED_UPLOAD_PATH.length));
}

/** The request's path when it targets the embedded upload endpoint. */
function uploadPath(input: RequestInfo | URL): string | undefined {
  const url = typeof input === "string" || input instanceof URL ? input.toString() : input.url;
  try {
    const { pathname } = new URL(url, globalThis.location?.origin);
    return pathname.startsWith(EMBEDDED_UPLOAD_PATH) ? pathname : undefined;
  } catch {
    return undefined;
  }
}

function json(value: unknown, status: number): Response {
  return new Response(JSON.stringify(value), {
    headers: { "content-type": "application/json" },
    status,
  });
}
