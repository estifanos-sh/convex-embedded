import { NativeEmbeddedClient, type NativeClientOptions } from "../runtime/native";
import { loadNativeModule } from "./artifact";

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
 * Options for the Node native-storage client.
 *
 * @remarks Provide the generated module graph and schema when opening a Node process. The native
 * store owns durable local state; a hosted `url` is optional.
 * @public
 */
export type ConvexEmbeddedClientOptions = NativeClientOptions;

/**
 * Node client backed by the packaged native storage artifact.
 *
 * @remarks One instance owns its local store until {@link close} resolves. Call `open()` before
 * running functions or opening collaborative fields.
 * @public
 */
export class ConvexEmbeddedClient extends NativeEmbeddedClient {
  /**
   * Creates a Node client without opening its durable store.
   *
   * @param options Module graph, store, and optional hosted replication settings.
   */
  constructor(options: NativeClientOptions) {
    super(options, loadNativeModule);
  }
}
