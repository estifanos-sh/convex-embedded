import {
  EmbeddedClient,
  type ConvexModules,
  type OpenTelemetry,
  validateLoadedSetupIdentity,
} from "./client";
import { LocalModules } from "./local-modules";
import type { ConvexEmbeddedSchema } from "../schema/define";
import type { StorageArtifact } from "../storage/artifact";
import { NativeStore } from "../storage/native";
import { Store } from "../storage/store";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";

/**
 * Shared configuration shape behind the Node and Bun public client options.
 *
 * @remarks Platform entrypoints expose this shape as `ConvexEmbeddedClientOptions`; import that
 * alias instead of this runtime module.
 */
export interface NativeClientOptions {
  /** Placement-aware application schema generated for this process. */
  schema: ConvexEmbeddedSchema;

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

/** The Node and Bun client: one loaded storage artifact, opened at the durable path. @internal */
export class NativeEmbeddedClient extends EmbeddedClient {
  constructor(options: NativeClientOptions, artifact: StorageArtifact) {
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
