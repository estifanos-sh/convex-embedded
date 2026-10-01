import { storageError } from "../../src/lib/error";
import { createRequire } from "node:module";

import { Artifact, type ArtifactHost, type ArtifactModule } from "../../src/storage/artifact";
import { Host } from "../../src/storage/host";
import {
  AddonTransport,
  NativeStore,
  type NativeBinding,
  type NativeMerge,
  type NativeWal,
} from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import { EmbeddedClient } from "../../src/runtime/client";
import type { ConvexEmbeddedClientOptions } from "../../src/node/client";
import { NativeHost } from "../../src/node/host";
import { unhex } from "../../src/merge/identity";
import type { FieldRef, MergeFieldPort, MergeManifest } from "../../src/storage/types";
import { type Drawn, FakeBinding } from "./fake/binding";

type FieldDrawn = Partial<Omit<NativeMerge, "manifestRead">> & {
  manifestRead?: (at: FieldRef) => Promise<Partial<MergeManifest> | null | undefined>;
  fenceWrite?: NativeWal["fenceWrite"];
  /** One read answered at a time; the batch the port sends is answered request by request. */
  fieldRead?: (at: FieldRef, requestJson: string) => Promise<string>;
};

let cached: ArtifactModule | undefined;

/** The packaged addon, loaded the way the Node client loads it. */
export function nativeModule(): ArtifactModule {
  cached ??= Artifact.open(host()).module;
  return cached;
}

/** A Node client over a given addon: one a test wraps or faults, which no env var can name. */
export function nativeClient(
  options: ConvexEmbeddedClientOptions,
  native: unknown,
): EmbeddedClient {
  return new EmbeddedClient(NativeHost.options(options, Artifact.decode(native, "native")));
}

/**
 * Draw every later merge actor the packaged addon mints from `seed`, in order, or at random again
 * without one. A counted gate seeds its actors, since which pages an identity lands in follows
 * its hash, so its costs read alike on every run of the same code.
 */
export function seedActors(seed?: bigint): void {
  const { testkitActors } = nativeModule() as unknown as {
    testkitActors?: (seed?: string) => void;
  };
  if (testkitActors === undefined) throw new Error("the addon was built without testkit");
  testkitActors(seed?.toString());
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
export const adapter = (inner: Drawn): Store<NativeStore> =>
  new Store(new NativeStore(new FakeBinding(inner)));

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
    return AddonTransport.open(
      await artifact.open(path, selectorKey, defaultIdentityKey),
      new Host(),
    );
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
  const raw = await artifact.open(path, selectorKey, defaultIdentityKey);
  let binding: NativeBinding;
  try {
    binding = AddonTransport.open(raw, new Host());
  } catch (error) {
    throw storageError(error);
  }
  const store = new Store(new NativeStore(binding));
  raws.set(store, raw);
  return store;
}

const raws = new WeakMap<object, object>();

/** What the testkit artifact adds to a store it opens, read off the raw addon store. */
interface Testkit {
  testkitLand(table: string, rowId: string, field: string, kind: string, update: Uint8Array): void;
  testkitDraft(table: string, rowId: string, field: string, kind: string, plan: string): string;
  testkitDraftVisibility(
    table: string,
    rowId: string,
    field: string,
    kind: string,
    target: string,
    visible: boolean,
  ): string;
}

function testkit(store: Store<NativeStore>): Testkit {
  const raw = raws.get(store);
  if (raw === undefined || !("testkitLand" in raw) || !("testkitDraft" in raw))
    throw new Error("build the native artifact with testkit");
  // The testkit artifact exports every `Testkit` method beside the one probed.
  return raw as unknown as Testkit;
}

type Kind = "count" | "doc" | "set" | "text";

/**
 * Lands an update another replica authored in one field of `store`, as the group a pull delivers:
 * the storage tests' stand-in for the deployment carrying it here. Needs the testkit artifact.
 */
export function land(
  store: Store<NativeStore>,
  at: FieldRef,
  kind: Kind,
  update: ArrayBuffer | Uint8Array,
): void {
  try {
    testkit(store).testkitLand(at.table, at.rowId, at.field, kind, new Uint8Array(update));
  } catch (error) {
    throw storageError(error);
  }
}

/** One group a store's field writer would author next, drafted and not committed. */
export interface Draft {
  readonly group: Uint8Array;
  readonly update: ArrayBuffer;
}

const draft = (json: string): Draft => {
  const parsed: { groupId: { bytes: number[] }; update: string } = JSON.parse(json);
  // A group token ends with the 24 bytes of the group it names.
  return {
    group: new Uint8Array(parsed.groupId.bytes).slice(-24),
    update: unhex(parsed.update).slice().buffer,
  };
};

/**
 * Drafts the group `plan` authors in one field of `store` without committing it: the update a
 * device hands another replica before its own store holds it. Needs the testkit artifact.
 */
export function drafted(store: Store<NativeStore>, at: FieldRef, kind: Kind, plan: string): Draft {
  try {
    return draft(testkit(store).testkitDraft(at.table, at.rowId, at.field, kind, plan));
  } catch (error) {
    throw storageError(error);
  }
}

/** Drafts a visibility group as `drafted` drafts a plan's. */
export function draftedVisibility(
  store: Store<NativeStore>,
  at: FieldRef,
  kind: Kind,
  target: { readonly bytes: ArrayBuffer; readonly key: string },
  visible: boolean,
): Draft {
  const token = JSON.stringify({ bytes: [...new Uint8Array(target.bytes)], key: target.key });
  try {
    return draft(
      testkit(store).testkitDraftVisibility(at.table, at.rowId, at.field, kind, token, visible),
    );
  } catch (error) {
    throw storageError(error);
  }
}

/**
 * A merge field port over a piecemeal native fake: only the operations the test exercises, with
 * a manifest completed to the shape the artifact answers with and no pending work by default.
 */
export function surface(partial: FieldDrawn): MergeFieldPort {
  const { manifestRead, fieldRead, fenceWrite, ...drawn } = partial;
  const merge: Partial<NativeMerge> = { fieldHas: async () => false, ...drawn };
  if (fieldRead) {
    merge.fieldReadBatch = (at, requests) =>
      Promise.all(
        requests.map(async (request) => {
          try {
            return { kind: "value" as const, value: await fieldRead(at, request) };
          } catch (error) {
            return {
              kind: "error" as const,
              error: error instanceof Error ? error.message : String(error),
            };
          }
        }),
      );
  }
  if (manifestRead) {
    merge.manifestRead = async (at) => {
      const manifest = await manifestRead(at);
      if (manifest === null || manifest === undefined) return null;
      return {
        ...at,
        kind: "doc",
        epoch: 0,
        version: 0,
        frontier: new Uint8Array(),
        acceptedFrontier: new Uint8Array(),
        held: true,
        ...manifest,
      };
    };
  }
  return new NativeStore(
    new FakeBinding({
      merge: () => merge,
      wal: () => ({ fenceWrite: fenceWrite ?? (async () => undefined) }),
    }),
  ).merge;
}
