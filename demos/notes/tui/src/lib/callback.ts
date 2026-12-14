import { randomBytes, timingSafeEqual } from "node:crypto";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";

import type { TokenBundle } from "@convex-dev/auth/react";

import { Signal } from "../../../lib/signal.ts";

/**
 * A browser sign-in, as `gh auth login` signs in: the web app's page at `?cli=<port>&state=<nonce>`
 * runs the passkey ceremony and posts the session it minted, a form of `state` and `session` (Convex
 * Auth's token bundle as JSON), to this machine's loopback at `/callback`. A post whose `state`
 * is not this sign-in's is refused and the sign-in keeps listening; the first good one ends it.
 *
 * `asked` from the port's `listening` event until a good post lands (`signed`) or the person
 * cancels (`closed`): no clock ends it.
 */
export type CallbackState =
  | { readonly kind: "idle" }
  | {
      readonly kind: "asked";
      readonly url: string;
      readonly nonce: string;
      readonly server: Server;
    }
  | { readonly kind: "signed"; readonly session: TokenBundle }
  | { readonly kind: "closed" };

/** A one-line page the browser shows once its post is answered. */
function page(response: ServerResponse, title: string, body: string): void {
  response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  response.end(
    `<!doctype html><meta charset="utf-8"><title>${title}</title><body style="font:16px system-ui;display:grid;place-items:center;height:90vh;margin:0"><p>${body}</p></body>`,
  );
}

export class Callback {
  readonly state = new Signal<CallbackState>({ kind: "idle" });
  constructor(private readonly site: string) {}

  /** Listens on a free loopback port and answers the page's URL to open once the port is bound. */
  async open(): Promise<string> {
    const current = this.state.get();
    if (current.kind === "asked") return current.url;
    const server = createServer((request, response) => {
      this.#receive(request, response).catch(() => {
        response.writeHead(400).end();
      });
    });
    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(0, "127.0.0.1", () => resolve());
    });
    const bound = server.address();
    // A TCP listen answers its address and port; only a pipe or an unbound server answers else.
    if (bound === null || typeof bound === "string") {
      server.close();
      return await Promise.reject(new RangeError("the sign-in callback bound no port"));
    }
    const { port } = bound;
    const nonce = randomBytes(32).toString("base64url");
    const url = new URL(this.site);
    url.searchParams.set("cli", String(port));
    url.searchParams.set("state", nonce);
    this.state.write({ kind: "asked", url: url.href, nonce, server });
    return url.href;
  }

  /** Drops a session once it was adopted, so the form shows again after a sign-out. */
  settle(): void {
    if (this.state.get().kind === "signed") this.state.write({ kind: "idle" });
  }

  close(): void {
    const current = this.state.get();
    if (current.kind !== "asked") return;
    current.server.close();
    current.server.closeAllConnections();
    this.state.write({ kind: "closed" });
  }

  async #receive(request: IncomingMessage, response: ServerResponse): Promise<void> {
    const { pathname } = new URL(request.url ?? "/", "http://127.0.0.1");
    if (request.method !== "POST" || pathname !== "/callback") {
      response.writeHead(404).end("not found");
      return;
    }
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(Buffer.from(chunk));
    const form = new URLSearchParams(Buffer.concat(chunks).toString("utf8"));
    const state = form.get("state");
    const session = decodeSession(form.get("session"));
    const current = this.state.get();
    if (current.kind !== "asked")
      return page(response, "Signed in", "Your terminal is already signed in.");
    if (state === null || !owns(current.nonce, state) || session === undefined)
      return page(response, "Not signed in", "This sign-in isn't the one your terminal asked for.");
    this.state.write({ kind: "signed", session });
    page(response, "Signed in", "Signed in. Go back to your terminal.");
    // Close lets this answer finish before the port goes.
    current.server.close();
  }
}

/** Whether `given` is `nonce`, compared in constant time. */
function owns(nonce: string, given: string): boolean {
  const a = Buffer.from(given);
  const b = Buffer.from(nonce);
  return a.length === b.length && timingSafeEqual(a, b);
}

/** Convex Auth's token bundle, as the page posts it, or `undefined` when the field is anything else. */
export function decodeSession(input: unknown): TokenBundle | undefined {
  if (typeof input !== "string") return undefined;
  let parsed: unknown;
  try {
    parsed = JSON.parse(input);
  } catch {
    return undefined;
  }
  if (typeof parsed !== "object" || parsed === null) return undefined;
  const accessToken = Reflect.get(parsed, "accessToken");
  const refreshToken = Reflect.get(parsed, "refreshToken");
  const refreshTokenExpiresAt = Reflect.get(parsed, "refreshTokenExpiresAt");
  const userId = Reflect.get(parsed, "userId");
  if (
    typeof accessToken !== "string" ||
    typeof refreshToken !== "string" ||
    typeof refreshTokenExpiresAt !== "number" ||
    typeof userId !== "string"
  )
    return undefined;
  return { accessToken, refreshToken, refreshTokenExpiresAt, userId };
}
