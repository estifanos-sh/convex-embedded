import type { ReadableStream } from "web-streams-polyfill";

import { inspect } from "../../chunks";

import type { Blob } from "../blobs/blob";
import type { FormData } from "../blobs/form";
import { collect, decodeBody, extractBody, used } from "./body";
import type { Forms } from "./forms";
import { named } from "../events/name";
import { Headers } from "./headers";

/** What `new Response` reads of its options. */
export interface ResponseOptions {
  status?: unknown;
  statusText?: unknown;
  headers?: unknown;
  url?: unknown;
}

// Convex's symbol-keyed response state (`udf-runtime/src/23_response.ts`), in its order.
const length = Symbol("[[contentLength]]");
export const redirected = Symbol("[[redirected]]");
export const kind = Symbol("[[responseType]]");

/** What `fetch` reads and sets of a `Response`. */
export interface ResponseObject {
  readonly status: number;
  readonly headers: Headers;
  [redirected]: boolean;
  [kind]: string;
}

export type ResponseConstructor = new (
  body?: unknown,
  options?: ResponseOptions | null,
) => ResponseObject;

/** The fetch standard's `Response` as Convex's runtime defines it (`udf-runtime/src/23_response.ts`). */
export class Responses {
  constructor(readonly forms: Forms) {}

  define(): ResponseConstructor {
    const forms = this.forms;

    class Response {
      _status: number;
      _statusText: unknown;
      _headers: Headers;
      _bodyStream: ReadableStream<Uint8Array> | null = null;
      _bodyUsed = false;
      _url: unknown;
      [length]: number | null;
      [redirected]: boolean;
      [kind]: string;

      static error(): Response {
        return new Response(null, { status: 500 });
      }

      static redirect(url: unknown, status?: unknown): Response {
        if (url === undefined || url === null) {
          throw new TypeError(`Cannot read properties of ${String(url)} (reading 'href')`);
        }
        const location = typeof url === "string" ? url : Reflect.get(Object(url), "href");
        return new Response(null, { status: status ?? 302, headers: new Headers({ location }) });
      }

      static json(data: unknown, init?: ResponseOptions | null): Response {
        const refused = "Failed to execute 'json' on 'Response': The data is not JSON serializable";
        if (data === undefined) throw new TypeError(refused);
        let body = "";
        try {
          body = JSON.stringify(data);
        } catch {
          throw new TypeError(refused);
        }
        const response = new Response(body, init);
        response.headers.set("content-type", "application/json");
        return response;
      }

      constructor(body?: unknown, options?: ResponseOptions | null) {
        const init = body === null || body === undefined ? null : decodeBody(body);
        let status: unknown = options?.status === undefined ? 200 : options.status;
        if (typeof status === "string") status = +status;
        if (
          typeof status !== "number" ||
          Number.isNaN(status) ||
          !Number.isInteger(status) ||
          status < 200 ||
          status > 599
        ) {
          throw new RangeError(
            "Failed to construct 'Response': The status provided is outside the range [200, 599].",
          );
        }
        this._status = status;
        this._statusText = options?.statusText ?? "";
        this._headers = new Headers(options?.headers ?? []);
        this._url = options?.url ?? "";
        this[length] = null;
        this[redirected] = false;
        this[kind] = "default";
        if (this._headers.get("content-length") !== null) {
          this[length] = Number(this._headers.get("content-length"));
        }
        if (init !== null) {
          const { stream, contentType, contentLength } = extractBody(init, forms);
          if (this._headers.get("content-type") === null && contentType !== null) {
            this._headers.set("content-type", contentType);
          }
          if (contentLength !== null) this[length] = contentLength;
          this._bodyStream = stream;
        } else {
          this._bodyStream = null;
        }
      }

      _markBodyUsed(method: string): void {
        if (this._bodyUsed) throw used(method, "Response");
        if (this._bodyStream !== null) this._bodyUsed = true;
      }

      _blob(): Promise<Blob> {
        return collect(this._bodyStream, this[length], this.headers.get("content-type") ?? "");
      }

      get bodyUsed(): boolean {
        return this._bodyUsed;
      }

      get headers(): Headers {
        return this._headers;
      }

      get ok(): boolean {
        return this._status >= 200 && this._status <= 299;
      }

      get status(): number {
        return this._status;
      }

      get statusText(): unknown {
        return this._statusText;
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

      clone(): Response {
        const pairs: [string, string][] = [];
        this._headers.forEach((value, name) => pairs.push([name, value]));
        const [first, second] = this._bodyStream === null ? [null, null] : this._bodyStream.tee();
        const cloned = new Response(null, {
          status: this._status,
          statusText: this._statusText,
          headers: pairs,
        });
        cloned._bodyStream = second;
        this._bodyStream = first;
        return cloned;
      }

      get url(): unknown {
        return this._url;
      }

      get type(): string {
        return this[kind];
      }

      inspect(): string {
        const properties = {
          bodyUsed: this._bodyUsed,
          headers: this._headers,
          ok: this.ok,
          status: this.status,
          statusText: this.statusText,
          url: this._url,
        };
        return `Response ${inspect(properties)}`;
      }

      toJSON(): object {
        return {};
      }

      get redirected(): boolean {
        return this[redirected];
      }
    }

    Object.defineProperty(Response.prototype, Symbol.toStringTag, {
      value: "Response",
      enumerable: false,
      writable: false,
      configurable: true,
    });
    named(Response, "Response");
    return Response;
  }
}
