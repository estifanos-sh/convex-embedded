import { AbortSignal } from "abortcontroller-polyfill/dist/abortcontroller";
import type { ReadableStream } from "web-streams-polyfill";

import { inspect, readable } from "../../chunks";

import type { Blob } from "../blobs/blob";
import type { FormData } from "../blobs/form";
import { stringOf } from "../blobs/string";
import { collect, decodeBody, extractBody, used } from "./body";
import type { Forms } from "./forms";
import { named } from "../events/name";
import { Headers } from "./headers";
import type { Uncatchable } from "../uncatchable";
import type { Fetched } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Fetched} */
export interface RequestOptions {
  method?: unknown;
  headers?: unknown;
  body?: unknown;
  signal?: unknown;
  redirect?: unknown;
  referrer?: unknown;
  keepalive?: unknown;
}

/** {@link Fetched} */
const METHODS = new Set(["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"]);
const REDIRECTS = new Set(["follow", "error", "manual"]);
/** {@link Fetched} */
const IGNORED = [
  ["cache", "credentials", "duplex"],
  ["integrity"],
  ["mode", "priority"],
  ["referrerPolicy"],
  ["window"],
] as const;

/** {@link Fetched} */
type Referrer = "no-referrer" | "client" | { url: string };

/** {@link Fetched} */
const referrerOf = (value: string): Referrer => {
  if (value === "") return "no-referrer";
  let parsed: URL;
  try {
    parsed = new URL(value);
  } catch {
    throw new TypeError(`Failed to construct 'Request': Referrer '${value}' is not a valid URL.`);
  }
  if (parsed.protocol === "about:" && parsed.pathname === "client") return "client";
  return { url: parsed.href };
};

/** {@link Fetched} */
export const length = Symbol("[[contentLength]]");

/** {@link Fetched} */
export interface RequestObject {
  readonly url: string;
  readonly method: string;
  readonly redirect: string;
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

/** {@link Fetched} */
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
      #signal: unknown;
      readonly #redirect: string;
      _referrer: Referrer;
      /** {@link Fetched} */
      readonly #keepalive: boolean;
      [length]: number | null;

      constructor(input: unknown, options?: RequestOptions | null) {
        if (input === undefined) throw new TypeError("Request URL is undefined");
        // docs/spec/runtime/shim.yaml, Fetched
        const href = input instanceof Request ? "" : stringOf(input);
        const ignored = (names: readonly string[]): boolean =>
          !(options instanceof Request) &&
          names
            .map((name) => (options ? Reflect.get(Object(options), name) : undefined) !== undefined)
            .includes(true);
        const declared = options?.body;
        const body = declared === null || declared === undefined ? null : decodeBody(declared);
        let present = ignored(IGNORED[0]);
        const headers = options?.headers;
        present = ignored(IGNORED[1]) || present;
        const rawKeepalive = options?.keepalive;
        const keepalive = rawKeepalive === undefined ? undefined : Boolean(rawKeepalive);
        const method = options?.method;
        present = ignored(IGNORED[2]) || present;
        const rawRedirect = options?.redirect;
        const redirect = rawRedirect === undefined ? undefined : String(rawRedirect);
        if (redirect !== undefined && !REDIRECTS.has(redirect)) {
          throw new TypeError(
            `Failed to construct 'Request': The provided value '${redirect}' is not a valid enum value of type RequestRedirect.`,
          );
        }
        const rawReferrer = options?.referrer;
        const referrer = rawReferrer === undefined ? undefined : stringOf(rawReferrer);
        present = ignored(IGNORED[3]) || present;
        const signal = options?.signal;
        present = ignored(IGNORED[4]) || present;
        this[length] = null;
        this.#signal = new AbortSignal();
        if (input instanceof Request) {
          this._url = validate(input.url);
          this._method = input.method;
          this._headers = new Headers(input.headers);
          this.#signal = input.signal;
          this.#redirect = input.#redirect;
          this._referrer = input._referrer;
          this.#keepalive = input.#keepalive;
        } else {
          this._url = validate(href);
          this._method = "GET";
          this._headers = new Headers([]);
          this.#redirect = "follow";
          this._referrer = "client";
          this.#keepalive = false;
        }
        // docs/spec/runtime/shim.yaml, Fetched
        if (
          declared !== undefined ||
          headers !== undefined ||
          keepalive !== undefined ||
          method !== undefined ||
          redirect !== undefined ||
          referrer !== undefined ||
          signal !== undefined ||
          present
        )
          this._referrer = "client";
        if (redirect !== undefined) this.#redirect = redirect;
        if (referrer !== undefined) this._referrer = referrerOf(referrer);
        if (keepalive !== undefined) this.#keepalive = keepalive;
        if (typeof method === "string") {
          this._method = METHODS.has(method.toUpperCase()) ? method.toUpperCase() : method;
        }
        if (headers !== undefined) this._headers = new Headers(headers);
        if (signal !== undefined && signal !== null) this.#signal = signal;
        if (body !== null) {
          if (this._method === "GET" || this._method === "HEAD") {
            throw new TypeError(
              "Failed to construct 'Request': Request with GET/HEAD method cannot have body.",
            );
          }
          if (this.#keepalive && readable(body) !== undefined) {
            throw new TypeError(
              "Failed to construct 'Request': keepalive cannot be used with a ReadableStream body.",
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

      get referrer(): string {
        const referrer = this._referrer;
        if (referrer === "no-referrer") return "";
        if (referrer === "client") return "about:client";
        return referrer.url;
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

      get redirect(): string {
        return this.#redirect;
      }

      get keepalive(): boolean {
        return this.#keepalive;
      }

      get signal(): unknown {
        return this.#signal;
      }

      get body(): ReadableStream<Uint8Array> | null {
        return this._bodyStream;
      }

      clone(): Request {
        const pairs: [string, string][] = [];
        this._headers.forEach((value, name) => pairs.push([name, value]));
        const [first, second] = this._bodyStream === null ? [null, null] : this._bodyStream.tee();
        const cloned = new Request(this._url, {
          method: this._method,
          headers: pairs,
          redirect: this.#redirect,
          keepalive: this.#keepalive,
        });
        cloned._referrer = this._referrer;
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

      get integrity(): never {
        return uncatchable.unimplemented("get integrity", "Request");
      }

      get isReloadNavigation(): never {
        return uncatchable.unimplemented("get isReloadNavigation", "Request");
      }

      get isHistoryNavigation(): never {
        return uncatchable.unimplemented("get isHistoryNavigation", "Request");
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
