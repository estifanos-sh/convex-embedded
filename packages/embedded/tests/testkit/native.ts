import { storageError } from "../../src/lib/error";
import { NodeArtifact } from "../../src/node/artifact";
import type { StorageArtifactModule } from "../../src/storage/artifact";
import {
  NativeStore,
  type BindingMergeManifest,
  type NativeBinding,
} from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { FieldRef, MergeFieldPort } from "../../src/storage/types";
import { forged } from "./value";

type FieldSketch = Partial<Omit<NativeBinding, "mergeManifestRead">> & {
  mergeManifestRead?: (at: FieldRef) => Promise<Partial<BindingMergeManifest> | null | undefined>;
};

let cached: StorageArtifactModule | undefined;

export function nativeModule(): StorageArtifactModule {
  if (!cached) cached = new NodeArtifact().open().module;
  return cached;
}

interface NativeStoreOptions {
  identityKey?: string;
  selectorKey?: string;
  defaultIdentityKey?: string;
}

/** A store over a partial native binding: each test supplies the operations it exercises. */
export const adapter = (inner: Partial<NativeBinding>): Store<NativeStore> =>
  new Store(new NativeStore(forged(inner)));

/** The merge field port a store exposes. */
export function native(store: Store): MergeFieldPort {
  return store.merge;
}

/** The raw binding a native artifact opens, with storage errors already translated. */
export async function openBinding(
  artifact: StorageArtifactModule["Store"],
  path: string,
  selectorKey?: string,
  defaultIdentityKey?: string,
): Promise<NativeBinding> {
  try {
    return await artifact.open(path, selectorKey, defaultIdentityKey);
  } catch (error) {
    throw storageError(error);
  }
}

/**
 * Opens a store directly on an artifact's `Store` export, below the client.
 *
 * @remarks
 * Production opens carry the client's fixed selector and default identity keys, so
 * `openArtifactStore` takes neither. A storage test drives the binding itself and chooses both.
 */
export async function openNativeStore(
  artifact: StorageArtifactModule["Store"],
  path: string,
  options: NativeStoreOptions = {},
): Promise<Store<NativeStore>> {
  const selectorKey = options.selectorKey ?? options.identityKey;
  const defaultIdentityKey = options.defaultIdentityKey ?? options.identityKey;
  return new Store(
    new NativeStore(await openBinding(artifact, path, selectorKey, defaultIdentityKey)),
  );
}

/**
 * A merge field port over a piecemeal native fake: only the operations the test exercises, with
 * a manifest completed to the shape the artifact answers with and no pending work by default.
 */
export function surface(partial: FieldSketch): MergeFieldPort {
  const manifestRead = partial.mergeManifestRead;
  const binding: Partial<NativeBinding> = {
    mergeFieldHasPending: async () => false,
    ...partial,
    mergeManifestRead: undefined,
    ...(manifestRead
      ? {
          mergeManifestRead: async (at) => {
            const manifest = await manifestRead(at);
            if (manifest === null || manifest === undefined) return manifest;
            return {
              ...at,
              kind: "doc",
              epoch: 0n,
              version: 0n,
              frontier: new Uint8Array(),
              acceptedFrontier: new Uint8Array(),
              acceptedCursor: null,
              checkpoint: null,
              held: true,
              ...manifest,
            };
          },
        }
      : {}),
  };
  return new NativeStore(forged(binding)).merge;
}
