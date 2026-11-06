import type { BaseConvexClientOptions } from "convex/browser";

import { EmbeddedClient } from "../client/client";
import type { Functions } from "../client/described";
import type { BundleIdentity } from "../worker/identity";
import { WorkerRunner } from "./proxy";

/**
 * Browser client configuration: Convex's client options.
 *
 * @remarks A Convex option the device cannot honour is refused `EMBEDDED_UNSUPPORTED`.
 * @public
 */
export interface ConvexEmbeddedClientOptions extends BaseConvexClientOptions {
  /** @internal */
  readonly __convexEmbeddedClientOptionsBrand?: never;
}

/**
 * The browser client over the dedicated-worker OPFS runtime: the page realm coordinates lifecycle
 * and exposes the client API while the worker owns durable storage and merge execution. The
 * entry binds the bundle the adapter compiled in.
 */
export class BrowserClient extends EmbeddedClient {
  constructor(
    url: string | undefined,
    options: ConvexEmbeddedClientOptions,
    bundle: BundleIdentity,
    functions: Functions,
  ) {
    const remote = url === undefined ? undefined : { url };
    super({
      convex: options,
      hosted: remote,
      runner: new WorkerRunner({ bundle, functions, remote }),
    });
  }
}
