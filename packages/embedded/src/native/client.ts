import type { ConvexOptions } from "../client/client";
import type { OpenTelemetry } from "../client/otel";
import { embeddedSchema, pack } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { ProcessClient } from "../client/process";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import native from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import { MobileCrypto } from "./crypto";
import { MobileRuntime } from "./runtime";
import { Sheet } from "./sheet";
import { handle } from "../client/handle";

const DEFAULT_PATH = "embedded.store";

/**
 * React Native client configuration for the device-local store and optional replication, beside
 * Convex's client options.
 *
 * @remarks `path` selects the on-device database. A Convex option the device cannot honour is
 * not in the type, and one passed anyway is refused `EMBEDDED_UNSUPPORTED`.
 * @public
 */
export interface ConvexEmbeddedClientOptions extends ConvexOptions {
  /** The application's `@opentelemetry/api` module; every diagnostic span is mirrored into it. */
  otel?: OpenTelemetry;
  /**
   * The store's path: an absolute path, or one relative to `ConvexEmbedded/` in Application
   * Support on iOS and `convex-embedded/` in `filesDir` on Android. The device pack is placed beside
   * it as `<path>.pack`. @defaultValue `"embedded.store"`
   */
  path?: string;
  /**
   * The Keychain access group both of the store's secret slots, its own key and the device's key,
   * are read and filled in on iOS, as Swift's `keychainAccessGroup`: an app and its extensions
   * that share the group and the store's App Group container share one key. A group the
   * application's entitlements do not grant refuses the open `EMBEDDED_INVALID_ARGUMENT`. Android ignores
   * it. @defaultValue the application's default Keychain access group
   */
  keychainAccessGroup?: string;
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
 * export const client = new ConvexEmbeddedClient(deploymentUrl, { path: "embedded-demo.store" });
 * ```
 * @public
 */
export class ConvexEmbeddedClient extends ProcessClient {
  /**
   * Creates a React Native client without opening its store.
   *
   * @param url The Convex deployment URL, as `ConvexReactClient` takes it. Omit it to keep all
   * work on this device.
   * @param options Convex's client options and the store's `path`.
   * @throws {@link EmbeddedError} `EMBEDDED_INVALID_ARGUMENT` when `path` is empty or contains a NUL
   * character; `EMBEDDED_UNSUPPORTED` for a Convex option the device cannot honour.
   */
  constructor(url?: string, options: ConvexEmbeddedClientOptions = {}) {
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
      hosted: url === undefined ? undefined : { url },
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      otel: options.otel,
      store: {
        place: () => runtime.place(`${path}.pack`, pack),
        schema: embeddedSchema.runtimeStoreSchema,
        delete: () => runtime.delete(path, options.keychainAccessGroup),
        open: () => runtime.store(path, options.keychainAccessGroup),
      },
    });
    const sheet = new Sheet(this.tracer);
    this[handle].invites.subscribe((link) => {
      if (link !== undefined) void sheet.present(link);
    });
  }
}
