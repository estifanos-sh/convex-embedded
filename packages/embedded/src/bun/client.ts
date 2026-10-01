import { EmbeddedClient } from "../runtime/client";
import { Artifact } from "../storage/artifact";
import type { ConvexEmbeddedClientOptions as NodeClientOptions } from "../node/client";
import { NativeHost } from "../node/host";

/**
 * Options for the Bun native-storage client.
 *
 * @public
 */
export interface ConvexEmbeddedClientOptions extends NodeClientOptions {
  /**
   * The addon `@estifanos-sh/convex-embedded/bun/native` exports. A program built with
   * `bun build --compile` passes it so the compiled binary embeds the addon; otherwise the client
   * loads the packaged one.
   */
  native?: unknown;
}

/**
 * Bun client backed by the native storage artifact.
 *
 * @remarks One instance owns its local store until {@link close} resolves. Call `open()` before
 * running functions.
 * @public
 */
export class ConvexEmbeddedClient extends EmbeddedClient {
  /**
   * Loads the native addon without opening the durable store.
   *
   * @param options Module graph, store, optional addon, and optional hosted replication settings.
   */
  constructor(options: ConvexEmbeddedClientOptions) {
    super(
      NativeHost.options(
        options,
        options.native === undefined
          ? NativeHost.artifact()
          : Artifact.decode(options.native, "ConvexEmbeddedClientOptions.native"),
      ),
    );
  }
}
