import { WsDialer } from "./socket";
import { NodeTransfer } from "./transfer";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedInvariantError, storageError } from "../lib/error";
import type { EmbeddedClientOptions } from "../runtime/client";
import { Artifact } from "../storage/artifact";
import { NativeStore } from "../storage/native";
import { Store } from "../storage/store";
import type { ConvexEmbeddedClientOptions } from "./client";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);

/** How a Node or Bun process loads its native addon and builds a client over it. */
export class NativeHost {
  /** The packaged addon for this platform, or the one `CONVEX_EMBEDDED_NATIVE` names. */
  static artifact(): Artifact {
    return Artifact.open({
      platform: process.platform,
      arch: process.arch,
      explicit: process.env.CONVEX_EMBEDDED_NATIVE,
      require,
      trace: (line) => {
        if (process.env.CONVEX_EMBEDDED_NATIVE_TRACE === "1") console.error(line);
      },
    });
  }

  static options(options: ConvexEmbeddedClientOptions, artifact: Artifact): EmbeddedClientOptions {
    return {
      hosted: options.url === undefined ? undefined : { url: options.url },
      localModules:
        options.local === undefined
          ? undefined
          : Object.fromEntries(
              Object.entries(options.local).map(([path, load]) => [`local/${path}`, load]),
            ),
      otel: options.otel,
      store: {
        modules: options.modules,
        schema: options.schema.runtime,
        delete: async () => {
          const { Store: addon } = artifact.module;
          if (addon.delete === undefined) {
            throw new EmbeddedInvariantError("The native artifact cannot delete a store.");
          }
          try {
            await addon.delete(options.path);
          } catch (error) {
            throw storageError(error);
          }
        },
        open: async () =>
          new Store(
            await NativeStore.open(
              artifact.module.Store,
              new NodeTransfer(),
              new WsDialer(),
              options.path,
              options.path,
              EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
            ),
          ),
      },
    };
  }
}
