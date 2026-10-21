import { TurboModuleRegistry, type TurboModule } from "react-native";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedError, storageError } from "../lib/error";
import { ICU_DATA } from "../lib/icu";
import { PACK_SERVED } from "../lib/served";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { Host } from "../storage/host";
import { NativeStore } from "../storage/native";
import type { Placed } from "../storage/types";
import type { Spec } from "../../specs/NativeConvexEmbedded";
import { MobileBlobs } from "./blobs";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID, CURRENT_WIRE_CONTRACT_ID } from "./contract";
import { JsiDecoder } from "./decoder";
import { StoreHandle } from "./handle";
import { MobileBinding } from "./store";

const CONTRACTS = [
  ["bridgeContractId", CURRENT_MOBILE_BRIDGE_CONTRACT_ID, "bridge"],
  ["wireContractId", CURRENT_WIRE_CONTRACT_ID, "runtime"],
  ["storageBindingContractId", CURRENT_STORAGE_BINDING_CONTRACT_ID, "storage"],
] as const;

/** React Native's own module naming where the JavaScript bundle was loaded from. */
interface SourceCode extends TurboModule {
  getConstants(): { scriptURL: string };
}

/** The linked native module, admitted only once it has proved it was built from this package. */
export class MobileRuntime {
  private readonly rows: JsiDecoder;

  private constructor(private readonly native: Spec) {
    this.rows = new JsiDecoder(native);
  }

  static open(native: Spec | null | undefined): MobileRuntime {
    if (!native) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        [
          "Convex Embedded native storage is not linked into this application.",
          "After installing @estifanos-sh/convex-embedded, rebuild the native application so React Native autolinking can include it.",
        ].join(" "),
      );
    }
    for (const [name, expected, part] of CONTRACTS) {
      if (native[name]() !== expected) {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          `Convex Embedded native ${part} does not match this JavaScript package. Rebuild the native application.`,
        );
      }
    }
    return new MobileRuntime(native);
  }

  /** The randomness the module serves Hermes, which has no Web Crypto of its own. */
  random(bytes: Uint8Array): void {
    this.native.random(bytes);
  }

  /**
   * Places the device pack `pack` in the directory `dir` from where the JavaScript bundle was
   * loaded: the server that serves it names every file the core streams into place, ICU's section
   * among them; else the library places them, off this thread, from beside the bundle in the
   * application, ICU's from the package's own data there.
   */
  async place(
    dir: string,
    pack: { root: string; files: Record<string, unknown> },
  ): Promise<Placed> {
    try {
      const bundle = TurboModuleRegistry.get<SourceCode>("SourceCode")?.getConstants().scriptURL;
      const server = bundle === undefined ? undefined : /^https?:\/\/[^/]+/.exec(bundle)?.[0];
      if (server === undefined)
        return { root: await this.native.place(dir, pack.root, ICU_DATA.file), files: [] };
      const files = [...Object.keys(pack.files), ICU_DATA.file].map((file) => ({
        file,
        url: `${server}${PACK_SERVED}${file}`,
      }));
      return { root: `${this.native.resolve(dir)}/${pack.root}`, files };
    } catch (error) {
      throw storageError(error);
    }
  }

  /** Deletes the store at `path`, refused while a store holds it open. */
  async delete(path: string): Promise<void> {
    try {
      await this.native.remove(path);
    } catch (error) {
      throw storageError(error);
    }
  }

  async store(path: string): Promise<NativeStore> {
    try {
      const host = new Host();
      const native = await StoreHandle.open(
        this.native,
        host,
        path,
        EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      );
      const binding = new MobileBinding(native, host);
      return new NativeStore(
        binding,
        host,
        undefined,
        this.rows,
        binding.client,
        binding.lifecycle,
        binding.watches,
        binding.calls,
        binding.schedule,
        binding.functions,
        binding.files,
        binding.installs,
        binding.scope,
        new MobileBlobs(native, binding.files),
      );
    } catch (error) {
      throw storageError(error);
    }
  }
}
