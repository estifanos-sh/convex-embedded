import { EmbeddedAuthState, EmbeddedClient } from "../runtime/client";
import type { BundleIdentity } from "../worker/identity";
import type { LocalModuleMap } from "../runtime/registry";
import { WorkerRunner } from "./proxy";

/**
 * Browser client configuration.
 *
 * @remarks Omit `url` for a device-only client; supplying it enables hosted replication.
 * @public
 */
export interface ConvexEmbeddedClientOptions {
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
  constructor(
    options: ConvexEmbeddedClientOptions,
    bundle: BundleIdentity,
    localModules: LocalModuleMap | undefined,
  ) {
    const authState = new EmbeddedAuthState();
    const remote = options.url === undefined ? undefined : { url: options.url };
    super({
      authState,
      hosted: remote,
      localModules,
      moduleGraphHash: bundle.moduleGraphHash,
      runner: new WorkerRunner({ bundle, remote }, remote === undefined ? undefined : authState),
    });
  }
}
