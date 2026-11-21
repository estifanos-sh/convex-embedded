import { WsDialer } from "./socket";
import { FileSlot } from "./slot";
import { NodeTransfer } from "./transfer";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  EmbeddedDefinitionError,
  EmbeddedError,
  EmbeddedInvariantError,
  errorMessage,
  storageError,
} from "../lib/error";
import { Artifact, type Dialed } from "../storage/artifact";
import { NativeStore } from "../storage/native";
import type { Labeled } from "../../../../docs/spec/sync/keys.yaml";
import { record, text } from "../lib/record";
import type { StoreSchema } from "../storage/types";
import type { ThreadHost } from "./thread";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);

export interface ThreadBundle {
  readonly root: string;
  readonly icu: string;
  readonly key?: string;
  readonly moduleGraphHash: string;
  readonly schemaHash: string;
}

/** What the store's thread is handed as its `workerData`. */
export interface ThreadData {
  readonly application: string;
  readonly path: string;
  readonly bundle: ThreadBundle;
}

export function decodeThreadData(input: unknown): ThreadData | undefined {
  const data = record(input);
  const bundle = record(data?.bundle);
  const application = text(data?.application);
  const path = text(data?.path);
  const root = text(bundle?.root);
  const icu = text(bundle?.icu);
  const key = text(bundle?.key);
  const moduleGraphHash = text(bundle?.moduleGraphHash);
  const schemaHash = text(bundle?.schemaHash);
  if (
    application === undefined ||
    path === undefined ||
    root === undefined ||
    icu === undefined ||
    moduleGraphHash === undefined ||
    schemaHash === undefined
  )
    return undefined;
  return {
    application,
    path,
    bundle: { root, icu, moduleGraphHash, schemaHash, ...(key === undefined ? {} : { key }) },
  };
}

/**
 * How a Node or Bun worker thread reaches its store: the addon it loaded, `ws` sockets and
 * `node:http` transfers, and the application its main thread named.
 */
/** The platform names a device's label gives ({@link Labeled}). */
const PLATFORMS: Partial<Record<NodeJS.Platform, string>> = {
  darwin: "macOS",
  linux: "Linux",
  win32: "Windows",
  freebsd: "FreeBSD",
  android: "Android",
};

export class NativeHost implements ThreadHost {
  readonly performers = { dialer: new WsDialer(), transfer: new NodeTransfer() };

  readonly path: string;
  readonly bundle: ThreadBundle;

  constructor(
    private readonly artifact: Artifact,
    private readonly data: ThreadData,
  ) {
    this.path = data.path;
    this.bundle = data.bundle;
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

  async schema(): Promise<StoreSchema> {
    try {
      const { Application } = await import("./application");
      return await (await Application.open(this.data.application)).storeSchema();
    } catch (error) {
      if (error instanceof EmbeddedError) throw error;
      throw new EmbeddedDefinitionError(errorMessage(error), { cause: error });
    }
  }

  dial(deployment: string, header?: string): Dialed | undefined {
    return this.artifact.dial(deployment, header);
  }

  async open(path: string): Promise<NativeStore> {
    return await NativeStore.open(
      this.artifact.module.Store,
      path,
      new FileSlot(path),
      `${process.versions.bun === undefined ? "Node" : "Bun"} on ${PLATFORMS[process.platform] ?? process.platform}`,
      path,
      EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      this.artifact.module.Endpoint,
    );
  }

  async delete(path: string): Promise<void> {
    const { Store: addon } = this.artifact.module;
    if (addon.delete === undefined)
      throw new EmbeddedInvariantError("The native artifact cannot delete a store.");
    try {
      await addon.delete(path);
      await new FileSlot(path).clear();
    } catch (error) {
      throw storageError(error);
    }
  }
}
