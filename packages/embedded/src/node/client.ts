import type { OpenTelemetry } from "../runtime/otel";
import type { ConvexModules } from "../runtime/client";
import { ProcessClient } from "../runtime/process";
import type { EmbeddedSchema } from "../schema/define";
import { NativeHost } from "./host";

/**
 * Options for the Node native-storage client.
 *
 * @remarks Provide the generated module graph and schema when opening a process. The native
 * store owns durable local state; a hosted `url` is optional.
 * @public
 */
export interface ConvexEmbeddedClientOptions {
  /** Placement-aware application schema generated for this process. */
  schema: EmbeddedSchema;

  /** Host and device-callable application modules. */
  modules: ConvexModules;

  /** Lazy loaders for device-only modules referenced by local setup actions. */
  local?: Record<string, () => Promise<unknown>>;

  /** Durable native-store path owned by this client. */
  path: string;

  /** Hosted Convex deployment URL. Omit it for device-only execution. */
  url?: string;

  /** The application's `@opentelemetry/api` module; every diagnostic span is mirrored into it. */
  otel?: OpenTelemetry;
}

/**
 * Node client backed by the packaged native storage artifact; `CONVEX_EMBEDDED_NATIVE` names a
 * source-built one instead.
 *
 * @remarks One instance owns its local store until {@link close} resolves. Call `open()` before
 * running functions.
 * @public
 */
export class ConvexEmbeddedClient extends ProcessClient {
  /**
   * Loads the native addon without opening the durable store.
   *
   * @param options Module graph, store, and optional hosted replication settings.
   */
  constructor(options: ConvexEmbeddedClientOptions) {
    super(NativeHost.options(options, NativeHost.artifact()));
  }
}
