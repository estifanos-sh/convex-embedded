import type { ReadableStream } from "web-streams-polyfill";

import { readable, streams } from "../../chunks";

import { Blob, type BlobPart, decodeBlobPart } from "../blobs/blob";
import { FormData } from "../blobs/form";
import { stringOf } from "../blobs/string";
import type { Forms } from "./forms";

/**
 * A request's or response's body as a blob, as Convex's `_blob` reads it
 * (`udf-runtime/src/23_request.ts`): a body of a known length is the stream itself, read later;
 * any other is read whole now.
 */
export const collect = async (
  stream: ReadableStream<Uint8Array> | null,
  length: number | null,
  type: string,
): Promise<Blob> => {
  if (stream === null) return Promise.resolve(new Blob());
  if (length !== null) return Blob.fromStream(stream, length, type);
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  const read = async (): Promise<void> => {
    const { done, value } = await reader.read();
    if (!done && value) {
      chunks.push(value);
      return read();
    }
  };
  await read();
  return new Blob(chunks, { type });
};

/** Convex's message for a body read twice. */
export const used = (method: string, owner: string): TypeError =>
  new TypeError(`Failed to execute '${method}' on '${owner}': body stream already read`);

/** `bytes` as the byte stream Convex's `extractStream` makes of a body the deployment holds. */
export const extract = (bytes: Uint8Array): ReadableStream<Uint8Array> => {
  let pending = bytes.byteLength > 0;
  return new (streams().ReadableStream)<Uint8Array>({
    type: "bytes",
    async pull(controller) {
      if (pending) {
        pending = false;
        return controller.enqueue(bytes);
      }
      return controller.close();
    },
  });
};

/** A body `new Request` and `new Response` take, as Convex's `convertBodyInit` converts it. */
export type BodyInit = FormData | ReadableStream<Uint8Array> | object | BlobPart;

/** The global `URLSearchParams` at the call, which Convex's body checks against. */
const decodeSearchParams = (input: unknown): object | undefined => {
  const params: unknown = Reflect.get(globalThis, "URLSearchParams");
  return typeof params === "function" && input instanceof params ? input : undefined;
};

/** `input` as Convex's `convertBodyInit` (`udf-runtime/src/22_body.ts`) converts a body. */
export const decodeBody = (input: unknown): BodyInit =>
  input instanceof FormData
    ? input
    : (readable(input) ?? decodeSearchParams(input) ?? decodeBlobPart(input));

/** A body's stream, content type and length, as Convex's `extractBody` makes them. */
export interface Extracted {
  stream: ReadableStream<Uint8Array>;
  contentType: string | null;
  contentLength: number | null;
}

export const extractBody = (body: BodyInit, forms: Forms): Extracted => {
  const stream = readable(body);
  if (stream !== undefined) return { stream, contentType: null, contentLength: null };
  let blob: Blob;
  let contentType: string | null = null;
  if (body instanceof FormData) {
    blob = forms.encode(body);
    contentType = blob.type;
  } else if (decodeSearchParams(body) !== undefined) {
    blob = new Blob([stringOf(body)]);
    contentType = "application/x-www-form-urlencoded;charset=UTF-8";
  } else if (typeof body === "string") {
    blob = new Blob([body]);
    contentType = "text/plain;charset=UTF-8";
  } else if (body instanceof Blob) {
    blob = body;
    contentType = body.type === "" ? null : body.type;
  } else {
    blob = new Blob([body]);
  }
  return { stream: blob.stream(), contentType, contentLength: blob.size };
};
