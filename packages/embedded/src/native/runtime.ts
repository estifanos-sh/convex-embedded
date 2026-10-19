import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedError, storageError } from "../lib/error";
import type { DataFile } from "../storage/call";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { Host } from "../storage/host";
import { NativeStore } from "../storage/native";
import { Store } from "../storage/store";
import type { Spec } from "../../specs/NativeConvexEmbedded";
import { MobileBlobs } from "./blobs";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID, CURRENT_WIRE_CONTRACT_ID } from "./contract";
import { JsiDecoder } from "./decoder";
import { NativeDialer } from "./dialer";
import { StoreHandle } from "./handle";
import { MobileBinding } from "./store";
import { MobileTransfer } from "./transfer";

const CONTRACTS = [
  ["bridgeContractId", CURRENT_MOBILE_BRIDGE_CONTRACT_ID, "bridge"],
  ["wireContractId", CURRENT_WIRE_CONTRACT_ID, "runtime"],
  ["storageBindingContractId", CURRENT_STORAGE_BINDING_CONTRACT_ID, "storage"],
] as const;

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

  /** Where the platform holds the ICU data it ships: a file, and the range of it the data is. */
  icu(): DataFile {
    const [file, offset, length] = this.native.icu().split("\n");
    const data = { file: file ?? "", offset: Number(offset), length: Number(length) };
    if (
      data.file === "" ||
      !Number.isSafeInteger(data.offset) ||
      !Number.isSafeInteger(data.length)
    ) {
      throw new EmbeddedError("EMBEDDED_RUNTIME", "The native module named no ICU data.");
    }
    return data;
  }

  /** Deletes the store at `path`, refused while a store holds it open. */
  async delete(path: string): Promise<void> {
    try {
      await this.native.remove(path);
    } catch (error) {
      throw storageError(error);
    }
  }

  async store(path: string): Promise<Store<NativeStore>> {
    try {
      const host = new Host();
      const native = new StoreHandle(
        this.native,
        await this.native.open(path, path, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY),
      );
      const binding = new MobileBinding(native, host);
      return new Store(
        new NativeStore(
          binding,
          host,
          new MobileTransfer(native),
          new NativeDialer(native),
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
        ),
      );
    } catch (error) {
      throw storageError(error);
    }
  }
}
