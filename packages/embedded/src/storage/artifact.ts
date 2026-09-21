import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { record } from "../lib/record";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "./contract";
import type { NativeArtifactStore } from "./native";

export interface StorageArtifactModule {
  bindingContractId(): string;
  contractId(): string;
  Store: NativeArtifactStore;
}

/** A loaded native or WASM artifact: the module both compiled-in contracts vouch for. */
export class StorageArtifact {
  constructor(readonly module: StorageArtifactModule) {}

  /** The artifact `value` loaded from `source`, or the first contract it fails to speak. */
  static decode(value: unknown, source: string): StorageArtifact {
    const module = record(value);
    if (module === undefined) throw new Error(`storage artifact is not a module: ${source}`);
    const bindingContractId = module.bindingContractId;
    if (typeof bindingContractId !== "function") {
      throw new Error(`storage artifact did not export bindingContractId: ${source}`);
    }
    const foundBinding: unknown = bindingContractId();
    if (foundBinding !== CURRENT_STORAGE_BINDING_CONTRACT_ID) {
      throw new Error(
        `storage artifact binding contract mismatch at ${source}: expected ${CURRENT_STORAGE_BINDING_CONTRACT_ID}, got ${String(foundBinding)}`,
      );
    }
    const contractId = module.contractId;
    if (typeof contractId !== "function") {
      throw new Error(`storage artifact did not export contractId: ${source}`);
    }
    const foundWire: unknown = contractId();
    if (foundWire !== CURRENT_WIRE_CONTRACT_ID) {
      throw new Error(
        `storage artifact wire contract mismatch at ${source}: expected ${CURRENT_WIRE_CONTRACT_ID}, got ${String(foundWire)}`,
      );
    }
    const Store = module.Store;
    const open = typeof Store === "function" ? Reflect.get(Store, "open") : record(Store)?.open;
    if (typeof open !== "function") {
      throw new Error(`storage artifact did not export Store.open: ${source}`);
    }
    // Both contract ids matched above, so `Store` is the binding those contracts describe.
    return new StorageArtifact(value as StorageArtifactModule);
  }
}
