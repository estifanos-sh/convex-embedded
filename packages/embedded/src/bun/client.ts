import { ThreadClient, type ConvexEmbeddedClientOptions } from "../node/client";

export type { ConvexEmbeddedClientOptions };

/**
 * Bun client backed by the native storage artifact, which its store's worker thread loads. It
 * takes the Node client's options and behaves as it does.
 *
 * @remarks One instance owns its local store until {@link close} resolves. `open()`, or the first
 * call, starts the worker thread. See `/platform/node`.
 * @public
 */
export class ConvexEmbeddedClient extends ThreadClient {
  /**
   * Starts nothing: `open()` starts the store's worker thread.
   *
   * @param url The Convex deployment URL, as Convex's clients take it; `undefined` keeps all work
   * on this device.
   * @param options Convex's client options, the application's generated module and the store.
   * @throws {@link EmbeddedError} `EMBEDDED_UNSUPPORTED` for a Convex option the device cannot
   * honour.
   */
  constructor(url: string | undefined, options: ConvexEmbeddedClientOptions) {
    super(url, options, new URL("./bun/worker.mjs", import.meta.url));
  }
}
