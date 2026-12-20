import type { ReadableStream } from "web-streams-polyfill";

import { readable, streams } from "../../chunks";

import { Blob, type BlobPart, decodeBlobPart } from "../blobs/blob";
import { FormData } from "../blobs/form";
import { stringOf } from "../blobs/string";
import type { Forms } from "./forms";
import type { Headers } from "./headers";
import type { Fetched } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Fetched} */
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

/** {@link Fetched} */
export interface Bodied {
  readonly headers: Headers;
  _markBodyUsed(method: string): void;
  _blob(): Promise<Blob>;
}

/** {@link Fetched} */
export class Reads {
  constructor(readonly forms: Forms) {}

  async blob(body: Bodied): Promise<Blob> {
    body._markBodyUsed("blob");
    return await body._blob();
  }

  async text(body: Bodied): Promise<string> {
    body._markBodyUsed("text");
    const blob = await body._blob();
    return blob.text();
  }

  async json(body: Bodied): Promise<unknown> {
    body._markBodyUsed("json");
    const blob = await body._blob();
    const text = await blob.text();
    return JSON.parse(text);
  }

  async arrayBuffer(body: Bodied): Promise<ArrayBuffer> {
    body._markBodyUsed("arrayBuffer");
    const blob = await body._blob();
    return blob.arrayBuffer();
  }

  async formData(body: Bodied): Promise<FormData> {
    body._markBodyUsed("formData");
    const blob = await body._blob();
    return this.forms.decode(blob, body.headers.get("content-type"));
  }
}

/** {@link Fetched} */
export const used = (method: string, owner: string): TypeError =>
  new TypeError(`Failed to execute '${method}' on '${owner}': body stream already read`);

/** {@link Fetched} */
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

/** {@link Fetched} */
export type BodyInit = FormData | ReadableStream<Uint8Array> | object | BlobPart;

/** {@link Fetched} */
const decodeSearchParams = (input: unknown): object | undefined => {
  const params: unknown = Reflect.get(globalThis, "URLSearchParams");
  return typeof params === "function" && input instanceof params ? input : undefined;
};

/** {@link Fetched} */
export const decodeBody = (input: unknown): BodyInit =>
  input instanceof FormData
    ? input
    : (readable(input) ?? decodeSearchParams(input) ?? decodeBlobPart(input));

/** {@link Fetched} */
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
