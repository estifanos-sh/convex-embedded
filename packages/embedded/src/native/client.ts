import type { BaseConvexClientOptions } from "convex/browser";

import type { OpenTelemetry } from "../client/otel";
import { embeddedSchema, pack } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { ProcessClient } from "../client/process";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import native from "../../specs/NativeConvexEmbedded";
import { MobileCrypto } from "./crypto";
import { MobileRuntime } from "./runtime";

const DEFAULT_PATH = "embedded.store";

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
  /**
   * The store's path: an absolute path, or one relative to `ConvexEmbedded/` in Application
   * Support on iOS and `convex-embedded/` in `filesDir` on Android. The device pack is placed beside
   * it as `<path>.pack`. @defaultValue `"embedded.store"`
   */
  path?: string;
  /** Hosted Convex deployment URL. Omit it to keep all work on this device. */
  url?: string;
}

/**
 * React Native client backed by the device-local native storage module: Convex's
 * `ConvexReactClient` surface, whose store and runtime run in the native core. The Metro adapter
 * (`/metro`) supplies the functions.
 *
 * @remarks Open one client per store path: two clients over one path contend for one store. See
 * `/platform/native`.
 * @example
 * ```ts
 * export const client = new ConvexEmbeddedClient({
 *   path: "embedded-demo.store",
 *   url: deploymentUrl,
 * });
 * ```
 * @public
 */
export class ConvexEmbeddedClient extends ProcessClient {
  /**
   * Creates a React Native client without opening its store.
   *
   * @param options Database path and optional hosted replication settings.
   * @throws {@link EmbeddedError} `EMBEDDED_INVALID_ARGUMENT` when `path` is empty or contains a NUL
   * character; `EMBEDDED_UNSUPPORTED` for a Convex option the device cannot honour.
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
        place: () => runtime.place(`${path}.pack`, pack),
        schema: embeddedSchema.runtimeStoreSchema,
        delete: () => runtime.delete(path),
        open: () => runtime.store(path),
      },
    });
  }
}
