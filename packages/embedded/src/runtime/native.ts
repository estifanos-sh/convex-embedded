import {
  createEmbeddedAuthState,
  EmbeddedClient,
  type ConvexLocalModules,
  type ConvexModules,
  type OpenTelemetry,
  validateLoadedSetupIdentity,
} from "./client";
import { record } from "../lib/record";
import { localGraphHash, localReferenceName } from "../local/internal";
import type { ConvexEmbeddedSchema } from "../schema/define";
import {
  openArtifactStore,
  validateStorageArtifact,
  type StorageArtifactModule,
} from "../storage/artifact";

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

/** @internal */
export class NativeEmbeddedClient extends EmbeddedClient {
  constructor(options: NativeClientOptions, loadNativeModule: () => StorageArtifactModule) {
    const authState = createEmbeddedAuthState();
    super({
      authState,
      hosted:
        options.url === undefined
          ? undefined
          : { url: options.url, convexClientHeader: options.convexClientHeader },
      otel: options.otel,
      start: async (setup) => {
        const local = options.local ? await namespaceLocalModules(options.local) : undefined;
        validateLoadedSetupIdentity(setup, local?.setupIdentities);
        const native =
          options.native === undefined
            ? loadNativeModule()
            : validateStorageArtifact(options.native, "ConvexEmbeddedClientOptions.native");
        return {
          schema: options.schema,
          modules: options.modules,
          localModules: local?.modules,
          localSetupIdentities: local?.setupIdentities,
          store: openArtifactStore(native.Store, options.path),
        };
      },
    });
  }
}

async function namespaceLocalModules(local: NonNullable<NativeClientOptions["local"]>): Promise<{
  modules: ConvexLocalModules;
  setupIdentities: Record<string, string>;
}> {
  const setupIdentities: Record<string, string> = {};
  const entries = await Promise.all(
    Object.entries(local).map(async ([modulePath, load]) => {
      const loaded = record(await load());
      if (loaded !== undefined) {
        for (const value of Object.values(loaded)) {
          const reference = localReferenceName(value);
          const graphHash = localGraphHash(value);
          if (reference !== undefined && graphHash !== undefined) {
            setupIdentities[reference] = graphHash;
          }
        }
      }
      return [`local/${modulePath}`, async () => loaded] as const;
    }),
  );
  return {
    modules: Object.fromEntries(entries),
    setupIdentities,
  };
}
