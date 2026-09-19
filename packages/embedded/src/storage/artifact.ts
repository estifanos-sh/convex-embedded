import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { storageError } from "../lib/error";
import { record } from "../lib/record";
import { StoreAdapter, type StoreBinding } from "./binding";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "./contract";

export interface StorageArtifactModule {
  bindingContractId(): string;
  contractId(): string;
  Store: {
    open(path: string, selectorKey?: string, defaultIdentityKey?: string): Promise<StoreBinding>;
  };
}

export function validateStorageArtifact(value: unknown, source: string): StorageArtifactModule {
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
  // A loaded native or wasm module: both contract ids matched above, so its `Store` is the
  // binding those contracts describe.
  return value as StorageArtifactModule;
}

export async function openArtifactStore(
  Store: StorageArtifactModule["Store"],
  path: string,
): Promise<StoreAdapter> {
  try {
    return new StoreAdapter(await Store.open(path, path, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY));
  } catch (error) {
    throw storageError(error);
  }
}
