import { storageError } from "../../src/lib/error";
import { loadNativeModule } from "../../src/node/artifact";
import type { StorageArtifactModule } from "../../src/storage/artifact";
import { StoreAdapter, type StoreBinding } from "../../src/storage/binding";
import type { NativeFieldSurface } from "../../src/storage/types";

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
/** An adapter over a partial binding or native surface: each test supplies what it exercises. */
export const adapter = (inner: Partial<StoreBinding> | Partial<NativeFieldSurface>): StoreAdapter =>
  new StoreAdapter(inner as StoreBinding);

/** A native merge surface a test fakes piecemeal: only the methods the test exercises. */
export const surface = (partial: Partial<NativeFieldSurface>): NativeFieldSurface =>
  partial as NativeFieldSurface;

/** The native merge surface a store exposes; a store without one fails the test here. */
export function native(store: StoreAdapter): NativeFieldSurface {
  const surface = store.nativeField;
  if (!surface) throw new Error("store has no native field surface");
  return surface;
}

/** The raw binding a native artifact opens, with storage errors already translated. */
export async function openBinding(
  Store: StorageArtifactModule["Store"],
  path: string,
  selectorKey?: string,
  defaultIdentityKey?: string,
): Promise<StoreBinding> {
  try {
    return await Store.open(path, selectorKey, defaultIdentityKey);
  } catch (error) {
    throw storageError(error);
  }
}

export async function openNativeStore(
  Store: StorageArtifactModule["Store"],
  path: string,
  options: NativeStoreOptions = {},
): Promise<StoreAdapter> {
  const selectorKey = options.selectorKey ?? options.identityKey;
  const defaultIdentityKey = options.defaultIdentityKey ?? options.identityKey;
  return new StoreAdapter(await openBinding(Store, path, selectorKey, defaultIdentityKey));
}
