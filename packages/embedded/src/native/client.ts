import type { BaseConvexClientOptions } from "convex/browser";

import type { OpenTelemetry } from "../runtime/otel";
import { embeddedManifest, embeddedSchema, pack } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { ProcessClient } from "../runtime/process";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import native from "../../specs/NativeConvexEmbedded";
import { MobileCrypto } from "./crypto";
import { MobileRuntime } from "./runtime";

const DEFAULT_PATH = "convex-embedded.sqlite3";

/**
 * React Native client configuration for the device-local store and optional replication, beside
 * Convex's client options.
 *
 * @remarks `path` selects the on-device database; `url` enables hosted replication. A Convex
 * option the device cannot honour is refused `EMBEDDED_UNSUPPORTED`.
 * @public
 */
export interface ConvexEmbeddedClientOptions extends BaseConvexClientOptions {
  /** The application's `@opentelemetry/api` module; every diagnostic span is mirrored into it. */
  otel?: OpenTelemetry;
  /** Database path. @defaultValue `"convex-embedded.sqlite3"` */
  path?: string;
  /** Hosted Convex deployment URL. Omit it to keep all work on this device. */
  url?: string;
}

/**
 * React Native client backed by the device-local native storage module.
 *
 * @remarks Open one client per application identity so local setup metadata and durable state use
 * the same database path.
 * @public
 */
export class ConvexEmbeddedClient extends ProcessClient {
  /**
   * Creates a React Native client without opening its store.
   *
   * @param options Database path and optional hosted replication settings.
   * @throws If `path` is empty or contains a NUL character.
   */
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const path = options.path ?? DEFAULT_PATH;
    if (path.length === 0 || path.includes("\0")) {
      throw new EmbeddedInvalidArgumentError(
        "Convex Embedded database path must be a non-empty string.",
      );
    }
    const runtime = MobileRuntime.open(native);
    MobileCrypto.open(globalThis, (bytes) => runtime.random(bytes));
    super({
      convex: options,
      hosted: options.url === undefined ? undefined : { url: options.url },
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      otel: options.otel,
      store: {
        manifest: embeddedManifest,
        place: () => runtime.place(`${path}.pack`, pack),
        schema: embeddedSchema.runtimeStoreSchema,
        delete: () => runtime.delete(path),
        open: () => runtime.store(path),
      },
    });
  }
}
