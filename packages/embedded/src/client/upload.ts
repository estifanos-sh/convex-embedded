/// <reference lib="dom" />

import type { EmbeddedClient } from "./client";
import { errorMessage } from "../lib/error";
import { record } from "../lib/record";
import type { UploadBody } from "../storage/types";
import { handle } from "./handle";
import { UploadToken } from "./upload-token";
import type { Uploaded } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Uploaded} */
export type ConvexEmbeddedUploadFetch = (
  input: RequestInfo | URL,
  init?: RequestInit,
) => Promise<Response>;

const encoder = new TextEncoder();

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
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const headers = new Headers(
        init?.headers ?? (input instanceof Request ? input.headers : undefined),
      );
      const { body, contentType } = await extractBody(input, init, headers.get("content-type"));
      return json(await this.client[handle].upload(url, body, contentType), 200);
    } catch (error) {
      return json({ error: errorMessage(error) }, 404);
    }
  };
}

// docs/spec/runtime/client.yaml, Uploaded
async function extractBody(
  input: RequestInfo | URL,
  init: RequestInit | undefined,
  headerType: string | null,
): Promise<{ body: UploadBody; contentType: string }> {
  const given = headerType ?? "";
  if (init?.body !== undefined) {
    const { body } = init;
    if (body === null) return { body: new Uint8Array(0), contentType: given };
    if (typeof Blob === "function" && body instanceof Blob) {
      return { body, contentType: given || body.type };
    }
    if (body instanceof Uint8Array) return { body, contentType: given };
    if (body instanceof ArrayBuffer) return { body: new Uint8Array(body), contentType: given };
    if (ArrayBuffer.isView(body)) {
      return {
        body: new Uint8Array(body.buffer, body.byteOffset, body.byteLength),
        contentType: given,
      };
    }
    if (typeof body === "string") {
      return { body: encoder.encode(body), contentType: given || "text/plain;charset=UTF-8" };
    }
    if (typeof URLSearchParams === "function" && body instanceof URLSearchParams) {
      return {
        body: encoder.encode(body.toString()),
        contentType: given || "application/x-www-form-urlencoded;charset=UTF-8",
      };
    }
    const request = new Request(input, init);
    const blob = await request.blob();
    return { body: blob, contentType: given || request.headers.get("content-type") || blob.type };
  }
  if (input instanceof Request) {
    // docs/spec/runtime/client.yaml, Uploaded
    const raw = record(input)?._bodyArrayBuffer;
    if (raw instanceof Uint8Array) return { body: raw, contentType: given };
    if (raw instanceof ArrayBuffer) return { body: new Uint8Array(raw), contentType: given };
    if (ArrayBuffer.isView(raw)) {
      return {
        body: new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength),
        contentType: given,
      };
    }
    const blob = await input.blob();
    return { body: blob, contentType: given || blob.type };
  }
  return { body: new Uint8Array(0), contentType: given };
}

function json(value: unknown, status: number): Response {
  return new Response(JSON.stringify(value), {
    headers: { "content-type": "application/json" },
    status,
  });
}
