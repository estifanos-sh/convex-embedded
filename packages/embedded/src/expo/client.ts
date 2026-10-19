import type { OpenTelemetry } from "../runtime/otel";
import { requireOptionalNativeModule } from "expo";
import * as Crypto from "expo-crypto";
import { embeddedManifest, embeddedSchema, localModules, pack } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { unbase64 } from "../lib/base64";
import { ProcessClient } from "../runtime/process";
import { ExpoCrypto } from "./crypto";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { ExpoRuntime, type NativeModule } from "./runtime";

const DEFAULT_PATH = "convex-embedded.sqlite3";

/**
 * Expo client configuration for the device-local SQLite store and optional replication.
 *
 * @remarks `path` selects the on-device database; `url` enables hosted replication.
 * @public
 */
export interface ConvexEmbeddedClientOptions {
  /** The application's `@opentelemetry/api` module; every diagnostic span is mirrored into it. */
  otel?: OpenTelemetry;
  /** SQLite database path. @defaultValue `"convex-embedded.sqlite3"` */
  path?: string;
  /** Hosted Convex deployment URL. Omit it to keep all work on this device. */
  url?: string;
}

/**
 * Expo client backed by the device-local native storage module.
 *
 * @remarks Open one client per application identity so local setup metadata and durable state use
 * the same database path.
 * @public
 */
export class ConvexEmbeddedClient extends ProcessClient {
  /**
   * Creates an Expo client without opening its SQLite store.
   *
   * @param options SQLite path and optional hosted replication settings.
   * @throws If `path` is empty or contains a NUL character.
   */
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const path = options.path ?? DEFAULT_PATH;
    if (path.length === 0 || path.includes("\0")) {
      throw new EmbeddedInvalidArgumentError(
        "Convex Embedded Expo database path must be a non-empty string.",
      );
    }
    ExpoCrypto.open(globalThis, {
      getRandomValues: (value) => Crypto.getRandomValues(value),
      randomUUID: () => Crypto.randomUUID(),
    });
    super({
      hosted: options.url === undefined ? undefined : { url: options.url },
      localModules,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      otel: options.otel,
      store: {
        manifest: embeddedManifest,
        pack: unbase64(pack),
        schema: embeddedSchema.runtimeStoreSchema,
        delete: () =>
          ExpoRuntime.open(
            requireOptionalNativeModule<NativeModule>("ConvexEmbeddedNative"),
          ).delete(path),
        open: () =>
          ExpoRuntime.open(requireOptionalNativeModule<NativeModule>("ConvexEmbeddedNative")).store(
            path,
          ),
      },
    });
  }
}
