import { normalizeStorageError } from "../../src/lib/error";
import { loadNativeModule } from "../../src/node/artifact";
import type { StorageArtifactModule } from "../../src/storage/artifact";
import { StoreAdapter, type StoreBinding } from "../../src/storage/binding";

let cached: StorageArtifactModule | undefined;

export function nativeModule(): StorageArtifactModule {
  if (!cached) cached = loadNativeModule();
  return cached;
}

interface NativeStoreOptions {
  identityKey?: string;
  selectorKey?: string;
  defaultIdentityKey?: string;
}

/**
 * Opens a store directly on an artifact's `Store` export, below the client.
 *
 * @remarks
 * Production opens carry the client's fixed selector and default identity keys, so
 * `openArtifactStore` takes neither. A storage test drives the binding itself and chooses both.
 */
export async function openNativeStore(
  Store: StorageArtifactModule["Store"],
  path: string,
  options: NativeStoreOptions = {},
): Promise<StoreAdapter> {
  const selectorKey = options.selectorKey ?? options.identityKey;
  const defaultIdentityKey = options.defaultIdentityKey ?? options.identityKey;
  try {
    return new StoreAdapter(
      (await Store.open(path, selectorKey, defaultIdentityKey)) as StoreBinding,
    );
  } catch (error) {
    throw normalizeStorageError(error);
  }
}
