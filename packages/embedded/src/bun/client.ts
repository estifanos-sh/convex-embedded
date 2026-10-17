import { ThreadClient, type ConvexEmbeddedClientOptions } from "../node/client";

export type { ConvexEmbeddedClientOptions };

/**
 * Bun client backed by the native storage artifact, which its store's worker thread loads.
 *
 * @remarks One instance owns its local store until {@link close} resolves. Call `open()` before
 * running functions.
 * @public
 */
export class ConvexEmbeddedClient extends ThreadClient {
  /**
   * Starts nothing: `open()` starts the store's worker thread.
   *
   * @param options The application's generated module, the store, and optional hosted replication.
   */
  constructor(options: ConvexEmbeddedClientOptions) {
    super(options, new URL("./bun/worker.mjs", import.meta.url));
  }
}
