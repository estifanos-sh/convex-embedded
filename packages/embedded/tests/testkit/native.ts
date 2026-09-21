import { storageError } from "../../src/lib/error";
import { createRequire } from "node:module";

import { Artifact, type ArtifactHost, type ArtifactModule } from "../../src/storage/artifact";
import {
  NativeStore,
  type BindingMergeManifest,
  type NativeBinding,
  type NativeMerge,
} from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { FieldRef, MergeFieldPort } from "../../src/storage/types";
import { forged } from "./value";

type Receiver = Exclude<keyof NativeBinding, "setup" | "commit" | "clear" | "close">;

const RECEIVERS: readonly Receiver[] = [
  "clock",
  "identity",
  "migration",
  "origin",
  "mutation",
  "doc",
  "merge",
  "ledger",
  "wal",
  "blob",
  "result",
  "id",
  "file",
  "upload",
  "schedule",
  "remote",
  "fence",
  "debug",
];

/** A native binding drawn piecemeal: each receiver carries only the operations a test exercises. */
export type NativeSketch = Partial<Pick<NativeBinding, "setup" | "commit" | "clear" | "close">> & {
  [K in Receiver]?: () => Partial<ReturnType<NativeBinding[K]>>;
};

type FieldSketch = Partial<Omit<NativeMerge, "manifestRead">> & {
  manifestRead?: (at: FieldRef) => Promise<Partial<BindingMergeManifest> | null | undefined>;
};

/** The sketch as a binding: a receiver the test never drew answers with no operations. */
export function sketch(partial: NativeSketch): NativeBinding {
  const complete: NativeSketch = { ...partial };
  for (const receiver of RECEIVERS) complete[receiver] ??= () => ({});
  return forged(complete);
}

let cached: ArtifactModule | undefined;

/** The packaged addon, loaded the way the Node client loads it. */
export function nativeModule(): ArtifactModule {
  cached ??= Artifact.open(host()).module;
  return cached;
}

export function host(explicit?: string): ArtifactHost {
  return {
    platform: process.platform,
    arch: process.arch,
    explicit: explicit ?? process.env.CONVEX_EMBEDDED_NATIVE,
    require: createRequire(import.meta.url),
    trace: () => undefined,
  };
}

interface NativeStoreOptions {
  identityKey?: string;
  selectorKey?: string;
  defaultIdentityKey?: string;
}

/** A store over a partial native binding: each test supplies the operations it exercises. */
export const adapter = (inner: NativeSketch): Store<NativeStore> =>
  new Store(new NativeStore(sketch(inner)));

/** The merge field port a store exposes. */
export function native(store: Store): MergeFieldPort {
  return store.merge;
}

/** The raw binding a native artifact opens, with storage errors already translated. */
export async function openBinding(
  artifact: ArtifactModule["Store"],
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
  artifact: ArtifactModule["Store"],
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
  const manifestRead = partial.manifestRead;
  const merge: Partial<NativeMerge> = {
    fieldHas: async () => false,
    ...partial,
    manifestRead: undefined,
    ...(manifestRead
      ? {
          manifestRead: async (at: FieldRef) => {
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
  return new NativeStore(sketch({ merge: () => merge })).merge;
}
