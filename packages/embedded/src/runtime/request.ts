import type { RequestMetadata } from "convex/server";

import { Hex } from "../lib/digest";

/**
 * The request a top-level run serves, shared with every function it calls, as Convex shares a
 * request's metadata down its call tree (convex-backend `request_metadata`). A device's run is no
 * HTTP request, so it has no `ip` or `userAgent`; its id is minted as Convex mints one
 * (`RequestId::new`, eight random bytes in hex), before any handler runs, so a replayed run's
 * entropy never spends it; a scheduled job's run names its job; and its token is the one the
 * client's provider last handed the session, held in memory alone.
 */
export class RunRequest {
  readonly requestId: string;
  readonly #authToken: string | null;

  constructor(
    readonly scheduledFunctionId: string | null,
    authToken: string | null,
  ) {
    this.requestId = Hex.encode(globalThis.crypto.getRandomValues(new Uint8Array(8)));
    this.#authToken = authToken;
  }

  get metadata(): RequestMetadata {
    return {
      ip: null,
      userAgent: null,
      requestId: this.requestId,
      scheduledFunctionId: this.scheduledFunctionId,
      authToken: this.#authToken,
    };
  }
}
