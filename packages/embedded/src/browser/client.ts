import type { BaseConvexClientOptions } from "convex/browser";

import { EmbeddedClient } from "../runtime/client";
import type { BundleIdentity } from "../worker/identity";
import { WorkerRunner } from "./proxy";

/**
 * Browser client configuration: Convex's client options beside the deployment's `url`.
 *
 * @remarks Omit `url` for a device-only client; supplying it enables hosted replication. A
 * Convex option the device cannot honour is refused `EMBEDDED_UNSUPPORTED`.
 * @public
 */
export interface ConvexEmbeddedClientOptions extends BaseConvexClientOptions {
  /** Hosted Convex deployment URL. Omit it to keep all work on this device. */
  url?: string;

  /** @internal */
  readonly __convexEmbeddedClientOptionsBrand?: never;
}

/**
 * The browser client over the dedicated-worker OPFS runtime: the page realm coordinates lifecycle
 * and exposes the client API while the worker owns durable storage and merge execution. The
 * entry binds the bundle the adapter compiled in.
 */
export class BrowserClient extends EmbeddedClient {
  constructor(options: ConvexEmbeddedClientOptions, bundle: BundleIdentity) {
    const remote = options.url === undefined ? undefined : { url: options.url };
    super({
      convex: options,
      hosted: remote,
      moduleGraphHash: bundle.moduleGraphHash,
      runner: new WorkerRunner({ bundle, remote }),
    });
  }
}
