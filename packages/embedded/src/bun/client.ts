import { NativeEmbeddedClient, type NativeClientOptions } from "../runtime/native";
import { loadBunNativeModule } from "./native";

export type {
  AuthTokenFetcher,
  ConvexLocalModules,
  ConvexModules,
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedMutationCause,
  EmbeddedMutationSettlement,
  EmbeddedReplicationConnectionState,
  EmbeddedRetainedRevision,
  Watch,
} from "../runtime/client";
export type { ConvexEmbeddedSchema } from "../schema/define";

/**
 * Options for the Bun native-storage client.
 *
 * @remarks Provide the generated module graph and schema when opening a Bun process. The native
 * store owns durable local state; a hosted `url` is optional.
 * @public
 */
export type ConvexEmbeddedClientOptions = NativeClientOptions;

/**
 * Bun client backed by the packaged native storage artifact.
 *
 * @remarks One instance owns its local store until {@link close} resolves. Call `open()` before
 * running functions or opening collaborative fields.
 * @public
 */
export class ConvexEmbeddedClient extends NativeEmbeddedClient {
  /**
   * Creates a Bun client without opening its durable store.
   *
   * @param options Module graph, store, and optional hosted replication settings.
   */
  constructor(options: NativeClientOptions) {
    super(options, loadBunNativeModule);
  }
}
