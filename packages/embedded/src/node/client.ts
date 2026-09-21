import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  EmbeddedClient,
  type ConvexModules,
  type OpenTelemetry,
  validateLoadedSetupIdentity,
} from "../runtime/client";
import { LocalModules } from "../runtime/local-modules";
import type { EmbeddedSchema } from "../schema/define";
import { Artifact } from "../storage/artifact";
import { NativeStore } from "../storage/native";
import { Store } from "../storage/store";

export type {
  ConvexLocalModules,
  ConvexModules,
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedReplicationConnectionState,
  EmbeddedSpan,
  EmbeddedSpanAttributes,
  EmbeddedSpanEvent,
  OpenTelemetry,
  Watch,
} from "../runtime/client";
export type { EmbeddedSchema } from "../schema/define";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);

/**
 * Options for the Node and Bun native-storage client.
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

  /** Value sent in the Convex-Client request header. */
  convexClientHeader?: string;

  /** Explicit native storage artifact, primarily for a platform adapter or test harness. */
  native?: unknown;

  /** The application's `@opentelemetry/api` module; every diagnostic span is mirrored into it. */
  otel?: OpenTelemetry;
}

/**
 * Node and Bun client backed by the packaged native storage artifact.
 *
 * @remarks One instance owns its local store until {@link close} resolves. Call `open()` before
 * running functions or opening collaborative fields.
 * @public
 */
export class ConvexEmbeddedClient extends EmbeddedClient {
  /**
   * Loads the native addon without opening the durable store.
   *
   * @param options Module graph, store, and optional hosted replication settings.
   */
  constructor(options: ConvexEmbeddedClientOptions) {
    const artifact =
      options.native === undefined
        ? Artifact.open({
            platform: process.platform,
            arch: process.arch,
            explicit: process.env.CONVEX_EMBEDDED_NATIVE,
            require,
            trace: (line) => {
              if (process.env.CONVEX_EMBEDDED_NATIVE_TRACE === "1") console.error(line);
            },
          })
        : Artifact.decode(options.native, "ConvexEmbeddedClientOptions.native");
    super({
      hosted:
        options.url === undefined
          ? undefined
          : { url: options.url, convexClientHeader: options.convexClientHeader },
      otel: options.otel,
      start: async (setup) => {
        const local =
          options.local === undefined
            ? undefined
            : await LocalModules.open(options.local, "local/");
        validateLoadedSetupIdentity(setup, local?.setupIdentities);
        return {
          schema: options.schema,
          modules: options.modules,
          localModules: local?.modules,
          localSetupIdentities: local?.setupIdentities,
          store: NativeStore.open(
            artifact.module.Store,
            options.path,
            options.path,
            EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
          ).then((binding) => new Store(binding)),
        };
      },
    });
  }
}
