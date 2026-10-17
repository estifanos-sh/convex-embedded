import { WsDialer } from "./socket";
import { NodeTransfer } from "./transfer";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedInvariantError, storageError } from "../lib/error";
import { Artifact } from "../storage/artifact";
import { NativeStore } from "../storage/native";
import { Store } from "../storage/store";
import { Application } from "./application";
import type { ThreadHost } from "./thread";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);

/** What the store's thread is handed as its `workerData`: the application and the store's path. */
export interface ThreadData {
  readonly application: string;
  readonly path: string;
}

/**
 * How a Node or Bun worker thread reaches its store: the addon it loaded, `ws` sockets and
 * `node:http` transfers, and the application its main thread named.
 */
export class NativeHost implements ThreadHost {
  readonly performers = { dialer: new WsDialer(), transfer: new NodeTransfer() };

  readonly path: string;

  constructor(
    private readonly artifact: Artifact,
    private readonly data: ThreadData,
  ) {
    this.path = data.path;
  }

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

  application(): Promise<Application> {
    return Application.open(this.data.application);
  }

  async open(path: string): Promise<Store<NativeStore>> {
    return new Store(
      await NativeStore.open(
        this.artifact.module.Store,
        this.performers.transfer,
        this.performers.dialer,
        path,
        path,
        EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      ),
    );
  }

  async delete(path: string): Promise<void> {
    const { Store: addon } = this.artifact.module;
    if (addon.delete === undefined)
      throw new EmbeddedInvariantError("The native artifact cannot delete a store.");
    try {
      await addon.delete(path);
    } catch (error) {
      throw storageError(error);
    }
  }
}
