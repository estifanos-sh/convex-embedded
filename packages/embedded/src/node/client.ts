import {
  createEmbeddedAuthState,
  EmbeddedClient,
  type ConvexLocalModules,
  type ConvexModules,
  validateLoadedSetupIdentity,
} from "../runtime/client";
import { localGraphHash, localReferenceName } from "../local/internal";
import type { ConvexEmbeddedSchema } from "../schema/define";
import { openArtifactStore, validateStorageArtifact } from "../storage/artifact";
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

export interface ConvexEmbeddedClientOptions {
  schema: ConvexEmbeddedSchema;

  modules: ConvexModules;

  local?: Record<string, () => Promise<unknown>>;

  path: string;

  url?: string;

  native?: unknown;
}

export class ConvexEmbeddedClient extends EmbeddedClient {
  constructor(options: ConvexEmbeddedClientOptions) {
    const authState = createEmbeddedAuthState();
    super({
      authState,
      hosted: options.url === undefined ? undefined : { url: options.url },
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
          authState,
          remote: options.url === undefined ? undefined : { url: options.url },
        };
      },
    });
  }
}

async function namespaceLocalModules(
  local: NonNullable<ConvexEmbeddedClientOptions["local"]>,
): Promise<{
  modules: ConvexLocalModules;
  setupIdentities: Record<string, string>;
}> {
  const setupIdentities: Record<string, string> = {};
  const entries = await Promise.all(
    Object.entries(local).map(async ([modulePath, load]) => {
      const loaded = await load();
      if (typeof loaded === "object" && loaded !== null) {
        for (const value of Object.values(loaded as Record<string, unknown>)) {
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
