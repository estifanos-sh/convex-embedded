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

/**
 * Expo client configuration for the device-local SQLite store and optional replication.
 *
 * @remarks `path` selects the on-device database; `url` enables hosted replication.
 * @public
 */
export interface ConvexEmbeddedClientOptions {
  /** Value sent in the Convex-Client request header when `url` enables replication. */
  convexClientHeader?: string;
  /** SQLite database path. @defaultValue `"convex-embedded.sqlite3"` */
  path?: string;
  /** Hosted Convex deployment URL. Omit it to keep all work on this device. */
  url?: string;
  /** Maximum time to wait for an individual hosted receive operation, in milliseconds. */
  receiveTimeoutMs?: number;
  /** Maximum time to wait for an individual hosted mutation operation, in milliseconds. */
  operationTimeoutMs?: number;
}

/**
 * Expo client backed by the device-local native storage module.
 *
 * @remarks Open one client per application identity so local setup metadata and durable state use
 * the same database path.
 * @public
 */
export class ConvexEmbeddedClient extends EmbeddedClient {
  /**
   * Creates an Expo client without opening its SQLite store.
   *
   * @param options SQLite path and optional hosted replication settings.
   * @throws If `path` is empty or contains a NUL character.
   */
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
              convexClientHeader: options.convexClientHeader,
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
                  convexClientHeader: options.convexClientHeader,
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
