import { Platform, TurboModuleRegistry, type TurboModule } from "react-native";
import type { Labeled } from "../../../../docs/spec/sync/keys.yaml";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedError, storageError } from "../lib/error";
import { ICU_DATA } from "../lib/icu";
import { PACK_SERVED } from "../lib/served";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { Host } from "../storage/host";
import { NativeStore } from "../storage/native";
import type { Placed } from "../storage/types";
import type { Spec } from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import { MobileBlobs } from "./blobs";
import { CURRENT_HOST_BRIDGE_CONTRACT_ID, CURRENT_WIRE_CONTRACT_ID } from "./contract";
import { JsiDecoder } from "./decoder";
import { StoreHandle } from "./handle";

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
          "Add @estifanos-sh/convex-embedded-react-native, at the version of @estifanos-sh/convex-embedded, to the application's own dependencies (autolinking links only direct dependencies), then rebuild the native application.",
        ].join(" "),
      );
    }
    try {
      native.admit(
        CURRENT_HOST_BRIDGE_CONTRACT_ID,
        CURRENT_WIRE_CONTRACT_ID,
        CURRENT_STORAGE_BINDING_CONTRACT_ID,
      );
    } catch (error) {
      const failure = storageError(error);
      // A module of another package may have no `admit`, which answers a `TypeError`.
      throw failure instanceof EmbeddedError
        ? failure
        : new EmbeddedError(
            "EMBEDDED_RUNTIME",
            "Convex Embedded native module does not match this JavaScript package. Rebuild the native application.",
            { cause: error },
          );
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
    pack: { root: string; files: Record<string, unknown>; key?: string },
  ): Promise<Placed> {
    try {
      const bundle = TurboModuleRegistry.get<SourceCode>("SourceCode")?.getConstants().scriptURL;
      const server = bundle === undefined ? undefined : /^https?:\/\/[^/]+/.exec(bundle)?.[0];
      const key = pack.key === undefined ? {} : { key: pack.key };
      if (server === undefined)
        return { root: await this.native.place(dir, pack.root, ICU_DATA.file), files: [], ...key };
      const files = [...Object.keys(pack.files), ICU_DATA.file].map((file) => ({
        file,
        url: `${server}${PACK_SERVED}${file}`,
      }));
      return { root: `${this.native.resolve(dir)}/${pack.root}`, files, ...key };
    } catch (error) {
      throw storageError(error);
    }
  }

  /**
   * Deletes the store at `path`, refused while a store holds it open, and the slot of its key, in
   * the Keychain access group `keychainAccessGroup` on iOS when one is given.
   */
  async delete(path: string, keychainAccessGroup?: string): Promise<void> {
    try {
      await this.native.remove(path, keychainAccessGroup ?? null);
    } catch (error) {
      throw storageError(error);
    }
  }

  /**
   * Opens the store at `path`, its slots in the Keychain access group `keychainAccessGroup` on iOS
   * when one is given.
   */
  async store(path: string, keychainAccessGroup?: string): Promise<NativeStore> {
    try {
      const host = new Host(nativeLabel());
      const native = await StoreHandle.open(
        this.native,
        host,
        path,
        EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        keychainAccessGroup,
      );
      return new NativeStore(native, host, this.rows, new MobileBlobs(native));
    } catch (error) {
      throw storageError(error);
    }
  }
}

/**
 * React Native's label of this device ({@link Labeled}): the idiom of an Apple device, or an
 * Android device's maker and model.
 */
function nativeLabel(): string {
  if (Platform.OS === "android")
    return `${Platform.constants.Manufacturer} ${Platform.constants.Model}`;
  if (Platform.OS === "ios") return IDIOMS[Platform.constants.interfaceIdiom] ?? "Apple device";
  return Platform.OS;
}

const IDIOMS: Partial<Record<string, string>> = {
  phone: "iPhone",
  pad: "iPad",
  mac: "Mac",
  tv: "Apple TV",
  vision: "Apple Vision Pro",
};
