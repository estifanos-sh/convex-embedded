import { Platform, TurboModuleRegistry, type TurboModule } from "react-native";
import type { Labeled } from "../../../../docs/spec/sync/keys.yaml";
import type {
  Admitted,
  Grouped,
  Idiom,
  Pack,
  Random,
} from "../../../../docs/spec/runtime/hermes.yaml";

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

/** {@link Pack} */
interface SourceCode extends TurboModule {
  getConstants(): { scriptURL: string };
}

/** {@link Admitted} */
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
      // docs/spec/runtime/hermes.yaml, Admitted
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

  /** {@link Random} */
  random(bytes: Uint8Array): void {
    this.native.random(bytes);
  }

  /** {@link Pack} */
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

  /** {@link Grouped} */
  async delete(path: string, keychainAccessGroup?: string): Promise<void> {
    try {
      await this.native.remove(path, keychainAccessGroup ?? null);
    } catch (error) {
      throw storageError(error);
    }
  }

  /** {@link Grouped} */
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

/** {@link Idiom} {@link Labeled} */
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
