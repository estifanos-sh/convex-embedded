/**
 * The storage artifact seam every adapter loads through.
 *
 * @remarks
 * Node, Bun, and the browser each locate a different build product — a NAPI addon, an addon a Bun
 * binary may embed, a napi-rs WASM module — but all three then hold the same module shape and owe
 * the same contract check. One declaration here keeps a single adapter's private copy from becoming
 * the normative one, which is also what `storageSurface()` in `scripts/contract.ts` pins.
 *
 * @packageDocumentation
 */
import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { normalizeStorageError } from "../lib/error";
import { StoreAdapter, type StoreBinding } from "./binding";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "./contract";

/**
 * Loaded storage artifact shape expected by every adapter.
 *
 * @internal
 */
export interface StorageArtifactModule {
  /** Exact storage binding contract exported by the artifact. */
  bindingContractId(): string;
  /** Hosted wire contract exported by the artifact. */
  contractId(): string;
  /** Store constructor exported by the artifact. */
  Store: {
    /** Opens an embedded store for the given storage path. */
    open(path: string, selectorKey?: string, defaultIdentityKey?: string): unknown;
  };
}

/**
 * Validates that a loaded artifact speaks both contracts this build was compiled against.
 *
 * @param value - The module a platform loader resolved.
 * @param source - The artifact path or option name to name in a failure.
 * @returns The same module, typed.
 * @throws If the module omits an export or answers a contract this build was not compiled against.
 *
 * @internal
 */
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

/**
 * Opens the embedded store a validated artifact's `Store` export owns.
 *
 * @param Store - The store constructor the artifact exported.
 * @param path - Storage path for the embedded database.
 * @returns The adapter wrapping the raw binding.
 * @throws A classified {@link EmbeddedError} when the store refuses to open.
 *
 * @internal
 */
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
