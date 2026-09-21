import { requireOptionalNativeModule } from "expo";
import * as Crypto from "expo-crypto";
import { embeddedManifest, embeddedSchema, localModules, modules } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { EmbeddedClient, stamp, type OpenTelemetry } from "../runtime/client";
import { validateLocalSetup } from "../local/internal";
import { LocalModules } from "../runtime/local-modules";
import { ExpoCrypto } from "./crypto";
import { ExpoRuntime, type NativeModule } from "./runtime";

export type {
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
  /** The application's `@opentelemetry/api` module; every diagnostic span is mirrored into it. */
  otel?: OpenTelemetry;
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
    ExpoCrypto.open(globalThis, {
      digest: async (_algorithm, data) =>
        await Crypto.digest(Crypto.CryptoDigestAlgorithm.SHA256, data),
      getRandomValues: (value) => Crypto.getRandomValues(value),
      randomUUID: () => Crypto.randomUUID(),
    });
    super({
      hosted:
        options.url === undefined
          ? undefined
          : {
              url: options.url,
              convexClientHeader: options.convexClientHeader,
              operationTimeoutMs: options.operationTimeoutMs,
              receiveTimeoutMs: options.receiveTimeoutMs,
            },
      otel: options.otel,
      start: async (setup) => {
        if (setup !== undefined) {
          const stamped = stamp(setup);
          if (stamped.graphHash !== embeddedIdentity.moduleGraphHash) {
            throw new Error("Candidate setup graph identity does not match the native runtime.");
          }
          await validateLocalSetup(stamped, localModules, "local");
        }
        const runtime = ExpoRuntime.open(
          requireOptionalNativeModule<NativeModule>("ConvexEmbeddedNative"),
        );
        return {
          localModules: (await LocalModules.open(localModules)).modules,
          manifest: embeddedManifest,
          moduleGraphHash: embeddedIdentity.moduleGraphHash,
          modules,
          storeSchema: embeddedSchema.runtimeStoreSchema,
          store: runtime.store(path),
        };
      },
    });
  }
}
