import { embeddedManifest, embeddedSchema, localModules, modules } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import {
  createEmbeddedAuthState,
  EmbeddedClient,
  validateLoadedSetupIdentity,
} from "../runtime/client";
import { localGraphHash, localReferenceName } from "../local/internal";
import { openExpoStore } from "./store";

export type {
  AuthTokenFetcher,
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

const DEFAULT_PATH = "convex-embedded.sqlite3";

export interface ConvexEmbeddedClientOptions {
  path?: string;
  url?: string;
  receiveTimeoutMs?: number;
  operationTimeoutMs?: number;
}

export class ConvexEmbeddedClient extends EmbeddedClient {
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const path = options.path ?? DEFAULT_PATH;
    if (path.length === 0 || path.includes("\0")) {
      throw new Error("Convex Embedded Expo database path must be a non-empty string.");
    }
    super({
      authState: createEmbeddedAuthState(),
      hosted:
        options.url === undefined
          ? undefined
          : {
              url: options.url,
              operationTimeoutMs: options.operationTimeoutMs,
              receiveTimeoutMs: options.receiveTimeoutMs,
            },
      start: async (setup) => {
        const local = await localModuleMetadata(localModules);
        validateLoadedSetupIdentity(setup, local.setupIdentities, embeddedIdentity.moduleGraphHash);
        return {
          localModules,
          localSetupIdentities: local.setupIdentities,
          manifest: embeddedManifest,
          moduleGraphHash: embeddedIdentity.moduleGraphHash,
          modules,
          remote:
            options.url === undefined
              ? undefined
              : {
                  url: options.url,
                  operationTimeoutMs: options.operationTimeoutMs,
                  receiveTimeoutMs: options.receiveTimeoutMs,
                },
          storeSchema: embeddedSchema.runtimeStoreSchema,
          store: openExpoStore(path),
        };
      },
    });
  }
}

async function localModuleMetadata(moduleLoaders: Record<string, () => Promise<unknown>>): Promise<{
  setupIdentities: Record<string, string>;
}> {
  const setupIdentities: Record<string, string> = {};
  for (const load of Object.values(moduleLoaders)) {
    const module = await load();
    if (typeof module !== "object" || module === null) continue;
    for (const value of Object.values(module as Record<string, unknown>)) {
      const reference = localReferenceName(value);
      const graphHash = localGraphHash(value);
      if (reference !== undefined && graphHash !== undefined) {
        setupIdentities[reference] = graphHash;
      }
    }
  }
  return { setupIdentities };
}
