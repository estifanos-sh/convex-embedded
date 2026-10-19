import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { unbase64 } from "../lib/base64";
import { EmbeddedError, EmbeddedInvariantError, storageError } from "../lib/error";
import { ICU_DATA } from "../lib/icu";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { Host } from "../storage/host";
import { NativeStore } from "../storage/native";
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

/** The manifest's name in the packer's output, which the library places a pack's manifest under. */
const MANIFEST = "manifest";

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
   * Places the device pack `pack` in the directory `dir` beside the platform's ICU data, off this
   * thread, and settles its manifest's path, which the core installs.
   */
  async place(
    dir: string,
    pack: { root: string; files: Record<string, { bytes?: string }> },
  ): Promise<string> {
    const files: Record<string, Uint8Array> = {};
    for (const [file, { bytes }] of Object.entries(pack.files)) {
      if (bytes === undefined)
        throw new EmbeddedInvariantError(`the pack file ${file} has no bytes`);
      files[file === pack.root ? MANIFEST : file] = unbase64(bytes);
    }
    try {
      return await this.native.place(dir, files, ICU_DATA.file);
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
        new MobileBlobs(native, binding.files),
      );
    } catch (error) {
      throw storageError(error);
    }
  }
}
