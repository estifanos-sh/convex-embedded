import { embeddedIdentity, embeddedShell } from "virtual:convex-embedded/identity";
import { BundleIdentity } from "./worker/identity";
import { EmbeddedDefinitionError } from "./lib/error";
import { BrowserClient, type ConvexEmbeddedClientOptions } from "./browser/client";
import { Shell } from "./browser/shell";
import { handle } from "./runtime/handle";

/**
 * A browser client backed by the dedicated-worker OPFS runtime.
 *
 * @extends EmbeddedClient
 * @remarks The page realm coordinates lifecycle and exposes the client API while the worker owns
 * durable storage and merge execution. Constructing it registers the app shell's service worker
 * the bundler plugin emitted, so the app loads with no network once it has loaded once.
 * @public
 */
export class ConvexEmbeddedClient extends BrowserClient {
  /**
   * Creates a browser client without opening its worker or OPFS store.
   *
   * @param options Browser storage and optional hosted replication settings.
   */
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const bundle = BundleIdentity.decode(embeddedIdentity);
    if (bundle === undefined) {
      throw new EmbeddedDefinitionError(
        "ConvexEmbeddedClient received a malformed bundle identity.",
      );
    }
    super(options, bundle);
    const shell = new Shell(embeddedShell);
    // The shell's install precaches every file the build wrote, the device pack's among them, so
    // it waits for the local runtime's open to settle rather than contend with it for the network.
    const stop = this[handle].connection.subscribe(({ local }) => {
      if (local.status === "idle" || local.status === "starting") return;
      stop();
      shell.install();
    });
  }
}

export * from "./public";
export type { ConvexEmbeddedClientOptions } from "./browser/client";
