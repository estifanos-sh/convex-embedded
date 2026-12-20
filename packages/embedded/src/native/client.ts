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
import type { Client, Grouped, Located } from "../../../../docs/spec/runtime/hermes.yaml";
import type { Mirrored } from "../../../../docs/spec/runtime/client.yaml";

const DEFAULT_PATH = "embedded.store";

/** {@link Client} */
export interface ConvexEmbeddedClientOptions extends ConvexOptions {
  /** {@link Mirrored} */
  otel?: OpenTelemetry;
  /** {@link Located} */
  path?: string;
  /** {@link Grouped} */
  keychainAccessGroup?: string;
}

/** {@link Client} */
export class ConvexEmbeddedClient extends ProcessClient {
  /** {@link Client} {@link Located} */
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
      hosted:
        url === undefined
          ? undefined
          : { url, authRefreshTokenLeewaySeconds: options.authRefreshTokenLeewaySeconds },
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
