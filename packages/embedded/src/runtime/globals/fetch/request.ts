import { AbortSignal } from "abortcontroller-polyfill/dist/abortcontroller";
import type { ReadableStream } from "web-streams-polyfill";

import { inspect } from "../../chunks";

import type { Blob } from "../blobs/blob";
import type { FormData } from "../blobs/form";
import { stringOf } from "../blobs/string";
import { collect, decodeBody, extractBody, used } from "./body";
import type { Forms } from "./forms";
import { named } from "../events/name";
import { Headers } from "./headers";
import type { Uncatchable } from "../uncatchable";

/** What `new Request` and `fetch` read of their options. */
export interface RequestOptions {
  method?: unknown;
  headers?: unknown;
  body?: unknown;
  signal?: unknown;
  redirect?: unknown;
}

const METHODS = new Set(["DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT"]);

/** Convex keeps a request's declared length under a symbol (`[[contentLength]]`). */
export const length = Symbol("[[contentLength]]");

/** What `fetch` reads of a `Request`. */
export interface RequestObject {
  readonly url: string;
  readonly method: string;
  readonly headers: Headers;
  readonly body: ReadableStream<Uint8Array> | null;
  readonly [length]: number | null;
}

export type RequestConstructor = new (
  input: unknown,
  options?: RequestOptions | null,
) => RequestObject;

const validate = (input: string): string => {
  const url = new URL(input);
  const protocol = url.protocol;
  if (protocol !== "http:" && protocol !== "https:") {
    throw new TypeError(
      `Unsupported URL scheme -- http and https are supported (scheme was ${protocol.slice(0, protocol.length - 1)})`,
    );
  }
  return url.href;
};

/** The fetch standard's `Request` as Convex's runtime defines it (`udf-runtime/src/23_request.ts`). */
export class Requests {
  constructor(
    readonly forms: Forms,
    readonly uncatchable: Uncatchable,
  ) {}

  define(): RequestConstructor {
    const forms = this.forms;
    const uncatchable = this.uncatchable;

    class Request {
      readonly _headers: Headers;
      readonly _url: string;
      readonly _method: string;
      _bodyStream: ReadableStream<Uint8Array> | null = null;
      _bodyUsed = false;
      _signal: unknown;
      [length]: number | null;

      constructor(input: unknown, options?: RequestOptions | null) {
        if (input === undefined) throw new TypeError("Request URL is undefined");
        const href = input instanceof Request ? "" : stringOf(input);
        const declared = options?.body;
        const body = declared === null || declared === undefined ? null : decodeBody(declared);
        this[length] = null;
        this._signal = new AbortSignal();
        if (input instanceof Request) {
          this._url = validate(input.url);
          this._method = input.method;
          this._headers = new Headers(input.headers);
          this._signal = input.signal;
        } else {
          this._url = validate(href);
          this._method = "GET";
          this._headers = new Headers([]);
        }
        const method = options?.method;
        if (typeof method === "string") {
          this._method = METHODS.has(method.toUpperCase()) ? method.toUpperCase() : method;
        }
        if (options?.headers !== undefined) this._headers = new Headers(options.headers);
        if (options?.signal !== undefined && options.signal !== null) this._signal = options.signal;
        if (body !== null) {
          if (this._method === "GET" || this._method === "HEAD") {
            throw new TypeError(
              "Failed to construct 'Request': Request with GET/HEAD method cannot have body.",
            );
          }
          const { stream, contentType, contentLength } = extractBody(body, forms);
          if (this._headers.get("content-type") === null && contentType !== null) {
            this._headers.set("content-type", contentType);
          }
          if (contentLength !== null) {
            this[length] = contentLength;
          } else if (this._headers.get("content-length") !== null) {
            this[length] = Number(this._headers.get("content-length"));
          }
          this._bodyStream = stream;
        } else if (input instanceof Request) {
          this._bodyStream = input._bodyStream;
          input._markBodyUsed("new Request()");
        } else {
          this._bodyStream = null;
        }
      }

      _markBodyUsed(method: string): void {
        if (this._bodyUsed) throw used(method, "Request");
        if (this._bodyStream !== null) this._bodyUsed = true;
      }

      _blob(): Promise<Blob> {
        return collect(this._bodyStream, this[length], this.headers.get("content-type") ?? "");
      }

      get headers(): Headers {
        return this._headers;
      }

      get url(): string {
        return this._url;
      }

      get method(): string {
        return this._method;
      }

      get bodyUsed(): boolean {
        return this._bodyUsed;
      }

      async blob(): Promise<Blob> {
        this._markBodyUsed("blob");
        return await this._blob();
      }

      async text(): Promise<string> {
        this._markBodyUsed("text");
        const blob = await this._blob();
        return blob.text();
      }

      async json(): Promise<unknown> {
        this._markBodyUsed("json");
        const blob = await this._blob();
        const text = await blob.text();
        return JSON.parse(text);
      }

      async arrayBuffer(): Promise<ArrayBuffer> {
        this._markBodyUsed("arrayBuffer");
        const blob = await this._blob();
        return blob.arrayBuffer();
      }

      async formData(): Promise<FormData> {
        this._markBodyUsed("formData");
        const blob = await this._blob();
        return forms.decode(blob, this._headers.get("content-type"));
      }

      get body(): ReadableStream<Uint8Array> | null {
        return this._bodyStream;
      }

      clone(): Request {
        const pairs: [string, string][] = [];
        this._headers.forEach((value, name) => pairs.push([name, value]));
        const [first, second] = this._bodyStream === null ? [null, null] : this._bodyStream.tee();
        const cloned = new Request(this._url, { method: this._method, headers: pairs });
        cloned._bodyStream = second;
        this._bodyStream = first;
        return cloned;
      }

      inspect(): string {
        const properties = {
          bodyUsed: this._bodyUsed,
          headers: this._headers,
          method: this._method,
          url: this._url,
        };
        return `Request ${inspect(properties)}`;
      }

      toJSON(): object {
        return {};
      }

      get destination(): never {
        return uncatchable.unimplemented("get destination", "Request");
      }

      get referrer(): never {
        return uncatchable.unimplemented("get referrer", "Request");
      }

      get referrerPolicy(): never {
        return uncatchable.unimplemented("get referrerPolicy", "Request");
      }

      get mode(): never {
        return uncatchable.unimplemented("get mode", "Request");
      }

      get credentials(): never {
        return uncatchable.unimplemented("get credentials", "Request");
      }

      get cache(): never {
        return uncatchable.unimplemented("get cache", "Request");
      }

      get redirect(): never {
        return uncatchable.unimplemented("get redirect", "Request");
      }

      get integrity(): never {
        return uncatchable.unimplemented("get integrity", "Request");
      }

      get keepalive(): never {
        return uncatchable.unimplemented("get keepalive", "Request");
      }

      get isReloadNavigation(): never {
        return uncatchable.unimplemented("get isReloadNavigation", "Request");
      }

      get isHistoryNavigation(): never {
        return uncatchable.unimplemented("get isHistoryNavigation", "Request");
      }

      get signal(): unknown {
        return this._signal;
      }

      get duplex(): never {
        return uncatchable.unimplemented("get duplex", "Request");
      }
    }

    Object.defineProperty(Request.prototype, Symbol.toStringTag, {
      value: "Request",
      enumerable: false,
      writable: false,
      configurable: true,
    });
    named(Request, "Request");
    return Request;
  }
}
