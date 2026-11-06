import {
  embeddedFunctions,
  embeddedIdentity,
  embeddedShell,
} from "virtual:convex-embedded/identity";
import { BundleIdentity } from "./worker/identity";
import { Functions } from "./client/described";
import { EmbeddedDefinitionError } from "./lib/error";
import { BrowserClient, type ConvexEmbeddedClientOptions } from "./browser/client";
import { Shell } from "./browser/shell";
import { handle } from "./client/handle";

/**
 * A browser client backed by the dedicated-worker OPFS runtime: Convex's `ConvexReactClient`,
 * whose calls run on the device and replicate with the deployment at `url`.
 *
 * @extends EmbeddedClient
 * @remarks The page realm coordinates lifecycle and exposes the client API while the worker owns
 * durable storage and merge execution; the tabs of an origin share one store through it. The
 * bundler adapter (`/vite` or `/unplugin`) supplies the functions and the worker, so the module
 * must be built by it. Constructing it registers the app shell's service worker the adapter
 * emitted, so the app loads with no network once it has loaded once. See `/platform/browser`.
 * @example
 * ```ts
 * export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL);
 * ```
 * @public
 */
export class ConvexEmbeddedClient extends BrowserClient {
  /**
   * Creates a browser client without opening its worker or OPFS store; `open()` or the first call
   * does.
   *
   * @param url The Convex deployment URL, as `ConvexReactClient` takes it. Omit it to keep all
   * work on this device.
   * @param options Convex's client options.
   * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` when the bundle identity is malformed, and
   * from `open()` or the first call when the worker cannot load the adapter's module;
   * `EMBEDDED_UNSUPPORTED` for a Convex option the device cannot honour.
   */
  constructor(url?: string, options: ConvexEmbeddedClientOptions = {}) {
    const bundle = BundleIdentity.decode(embeddedIdentity);
    const functions = Functions.decode(embeddedFunctions);
    if (bundle === undefined || functions === undefined) {
      throw new EmbeddedDefinitionError(
        "ConvexEmbeddedClient received a malformed bundle identity.",
      );
    }
    super(url, options, bundle, functions);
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
