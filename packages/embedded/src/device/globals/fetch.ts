import { Effect, type Port } from "../context/port";
import type { Natives } from "../engine";
import { FormData } from "./blobs/form";
import { extract } from "./fetch/body";
import { Forms } from "./fetch/forms";
import { Headers } from "./fetch/headers";
import { length, type RequestOptions, Requests } from "./fetch/request";
import { kind, redirected, Responses } from "./fetch/response";
import type { Globals } from "./globals";
import { Uncatchable } from "./uncatchable";

const REDIRECTS = new Set([301, 302, 303, 307, 308]);
/** The redirects `fetch` follows before it refuses, Convex's. */
const MOST_REDIRECTS = 20;
const BODY_HEADERS = ["Content-Encoding", "Content-Language", "Content-Location", "Content-Type"];

type Request = InstanceType<ReturnType<Requests["define"]>>;
type Response = InstanceType<ReturnType<Responses["define"]>>;

/** A fetch's answer as the core gives it (`port.ts`, `Effect.fetch`). */
interface Answer {
  status: number;
  statusText: string;
  headers: [string, string][];
  body: Uint8Array;
  url: string;
}

/** A failed fetch as Convex's `fetchFailure` words it: the target without its query or hash. */
const failure = (url: string, error: unknown): unknown => {
  if (typeof error === "object" && error !== null && Reflect.get(error, "name") === "AbortError")
    return error;
  const { origin, pathname, search, hash } = new URL(url);
  const target = `${origin}${pathname}`;
  const message: unknown =
    typeof error === "object" && error !== null ? Reflect.get(error, "message") : undefined;
  const cause = String(message ?? error)
    .replaceAll(url, () => target)
    .replaceAll(`${target}${search}${hash}`, () => target);
  return new TypeError(cause.includes(target) ? cause : `fetch to ${target} failed: ${cause}`);
};

const decodeAnswer = (input: unknown): Answer => {
  const field = (name: string): unknown =>
    typeof input === "object" && input !== null ? Reflect.get(input, name) : undefined;
  const headers = field("headers");
  const body = field("body");
  const statusText = field("statusText");
  const url = field("url");
  return {
    status: Number(field("status")),
    statusText: typeof statusText === "string" ? statusText : "",
    headers: Array.isArray(headers)
      ? headers.map((pair: unknown): [string, string] =>
          Array.isArray(pair) ? [String(pair[0]), String(pair[1])] : ["", ""],
        )
      : [],
    body: body instanceof ArrayBuffer ? new Uint8Array(body) : new Uint8Array(),
    url: typeof url === "string" ? url : "",
  };
};

/**
 * `Headers`, `FormData`, `Request`, `Response` and `fetch` (`udf-runtime/src/20_headers.ts`,
 * `21_formdata.ts`, `23_request.ts`, `23_response.ts`, `26_fetch.ts`). `fetch` exists in every function, as in
 * Convex's runtime, and works in an action alone: there it is the port's `fetch` effect; a query
 * or mutation is refused it, as Convex refuses the async operation, in a `TypeError` naming the
 * target.
 */
export class Fetch {
  constructor(readonly globals: Globals) {}

  install(): void {
    const natives = this.globals.engine.natives;
    const forms = new Forms(natives);
    const Request = new Requests(forms, new Uncatchable(natives.run)).define();
    const Response = new Responses(forms).define();
    const fetcher = new Fetcher(this.globals.port, natives, Request, Response);
    const fetch = async function (resource: unknown, options?: RequestOptions) {
      return fetcher.fetch(resource, options);
    };
    Object.assign(globalThis, { Headers, FormData, Request, Response, fetch });
  }
}

/** Convex's `fetch`: one request at a time through the port, following redirects in JavaScript. */
class Fetcher {
  constructor(
    readonly port: Port,
    readonly natives: Natives,
    readonly Request: ReturnType<Requests["define"]>,
    readonly Response: ReturnType<Responses["define"]>,
  ) {}

  async fetch(resource: unknown, init?: RequestOptions): Promise<Response> {
    let options = init;
    let request = new this.Request(resource, options);
    let response = await this.once(request);
    const mode = options?.redirect ?? "follow";
    if (mode === "manual") return response;
    let redirects = 0;
    while (redirects < MOST_REDIRECTS) {
      if (!REDIRECTS.has(response.status)) return response;
      if (mode === "error") throw new TypeError("fetch attempted redirect");
      const location = response.headers.get("Location");
      if (location === null) return response;
      redirects += 1;
      options = options ?? {};
      const url = new URL(location, request.url);
      const headers = request.headers;
      if (options.body instanceof ReadableStream) {
        if (response.status === 303) {
          options.body = null;
        } else {
          throw new TypeError("fetch cannot redirect with streamed body");
        }
      }
      if (
        ((response.status === 301 || response.status === 302) && request.method === "POST") ||
        (response.status === 303 && !["GET", "HEAD"].includes(request.method))
      ) {
        options.method = "GET";
        options.body = null;
        for (const name of BODY_HEADERS) headers.delete(name);
      }
      const from = new URL(request.url);
      if (!(from.origin === url.origin && from.port === url.port)) headers.delete("Authorization");
      const policy = response.headers.get("Referrer-Policy");
      if (policy && policy.length > 0) headers.set("Referrer-Policy", policy);
      options.headers = headers;
      request = new this.Request(url, options);
      response = await this.once(request);
      response[redirected] = true;
    }
    throw new TypeError("fetch too many redirects");
  }

  /** One request without redirects, Convex's `fetchWithoutRedirect`. */
  private async once(request: Request): Promise<Response> {
    const sent = await this.send(request);
    let answer: Answer;
    try {
      if (this.natives.run.kind() !== "action") {
        throw new Error(
          "Can't use fetch() in queries and mutations. Please consider using an action. See https://docs.convex.dev/functions/actions for more details.",
        );
      }
      if (this.natives.run.importing()) throw new Error("fetch() unsupported at import time");
      answer = decodeAnswer(await this.port.effect(Effect.fetch, sent));
    } catch (error) {
      throw failure(request.url, error);
    }
    const response = new this.Response(extract(answer.body), {
      status: answer.status,
      statusText: answer.statusText,
      headers: answer.headers,
      url: answer.url,
    });
    response[kind] = "basic";
    return response;
  }

  /** The request as the port's `fetch` takes it, its body read whole, as Convex's `convexV8ObjectFromRequest`. */
  private async send(request: Request): Promise<object> {
    const headers = [...request.headers.entries()];
    const declared = request[length];
    if (declared !== null && !request.headers.has("content-length")) {
      headers.push(["content-length", String(declared)]);
    }
    const stream = request.body;
    let body: ArrayBuffer | null = null;
    // Convex hands the body to the deployment as a stream it reads on its own: the stream is
    // locked at once, and a query's or mutation's refusal never waits for its end.
    if (stream !== null && this.natives.run.kind() !== "action") {
      stream.getReader();
    } else if (stream !== null) {
      const chunks: Uint8Array[] = [];
      for await (const chunk of stream) chunks.push(chunk);
      const total = chunks.reduce((sum, chunk) => sum + chunk.byteLength, 0);
      const bytes = new Uint8Array(total);
      let offset = 0;
      for (const chunk of chunks) {
        bytes.set(chunk, offset);
        offset += chunk.byteLength;
      }
      body = bytes.buffer;
    }
    return { url: request.url, method: request.method, headers, body };
  }
}
