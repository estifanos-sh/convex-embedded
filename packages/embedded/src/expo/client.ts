import { requireOptionalNativeModule } from "expo";
import * as Crypto from "expo-crypto";
import { embeddedManifest, embeddedSchema, localModules, modules } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { EmbeddedClient } from "../runtime/client";
import type { OpenTelemetry } from "../runtime/otel";
import { ExpoCrypto } from "./crypto";
import { ExpoRuntime, type NativeModule } from "./runtime";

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
      localModules,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      otel: options.otel,
      store: {
        manifest: embeddedManifest,
        modules,
        schema: embeddedSchema.runtimeStoreSchema,
        open: () =>
          ExpoRuntime.open(requireOptionalNativeModule<NativeModule>("ConvexEmbeddedNative")).store(
            path,
          ),
      },
    });
  }
}
