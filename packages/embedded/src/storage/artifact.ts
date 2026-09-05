import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { normalizeStorageError } from "../lib/error";
import { StoreAdapter, type StoreBinding } from "./binding";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "./contract";

export interface StorageArtifactModule {
  bindingContractId(): string;
  contractId(): string;
  Store: {
    open(path: string, selectorKey?: string, defaultIdentityKey?: string): unknown;
  };
}

export function validateStorageArtifact(value: unknown, source: string): StorageArtifactModule {
  const module = value as Partial<StorageArtifactModule>;
  if (typeof module.bindingContractId !== "function") {
    throw new Error(`storage artifact did not export bindingContractId: ${source}`);
  }
  const bindingContractId = module.bindingContractId();
  if (bindingContractId !== CURRENT_STORAGE_BINDING_CONTRACT_ID) {
    throw new Error(
      `storage artifact binding contract mismatch at ${source}: expected ${CURRENT_STORAGE_BINDING_CONTRACT_ID}, got ${bindingContractId}`,
    );
  }
  if (typeof module.contractId !== "function") {
    throw new Error(`storage artifact did not export contractId: ${source}`);
  }
  const contractId = module.contractId();
  if (contractId !== CURRENT_WIRE_CONTRACT_ID) {
    throw new Error(
      `storage artifact wire contract mismatch at ${source}: expected ${CURRENT_WIRE_CONTRACT_ID}, got ${contractId}`,
    );
  }
  if (typeof module.Store?.open !== "function") {
    throw new Error(`storage artifact did not export Store.open: ${source}`);
  }
  return module as StorageArtifactModule;
}

export async function openArtifactStore(
  Store: StorageArtifactModule["Store"],
  path: string,
): Promise<StoreAdapter> {
  try {
    return new StoreAdapter(
      (await Store.open(path, path, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY)) as StoreBinding,
    );
  } catch (error) {
    throw normalizeStorageError(error);
  }
}
