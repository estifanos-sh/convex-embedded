import { storageError } from "../../src/lib/error";
import { createRequire } from "node:module";

import { Artifact, type ArtifactHost, type ArtifactModule } from "../../src/storage/artifact";
import { Host } from "../../src/storage/host";
import { AddonTransport, NativeStore, type NativeBinding } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import { EmbeddedClient } from "../../src/runtime/client";
import type { ConvexEmbeddedClientOptions } from "../../src/node/client";
import { NativeHost } from "../../src/node/host";
import type { FieldRef, WriteBatch } from "../../src/storage/types";
import { unhex } from "../../src/merge/identity";
import { type Drawn, FakeBinding } from "./fake/binding";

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
  testkitPageWrite(page: string): string[];
  testkitMergeEffects(table: string, rowId: string, fields: string[]): string;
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

/** Drafts a visibility group as `drafted` drafts a plan's. */

/** One field's history as a pulled page carries it, bytes as hex. */
export interface PulledField {
  readonly table: string;
  readonly serverId: string;
  readonly row: string;
  readonly field: string;
  readonly kind: Kind;
  readonly lineage: string;
  readonly checkpoint: { bytes: string; hash: string; throughCursor?: string } | null;
  readonly effects: readonly {
    effectId: string;
    cursor: string;
    payload: string;
    hash: string;
    learned?: string;
  }[];
  readonly acceptedCursor?: string;
}

/**
 * Applies one pulled page through the store's own page write, as the driver writes a field's
 * history once it has paged it from the deployment. Needs the testkit artifact.
 */
export function pageWrite(store: Store<NativeStore>, page: PulledField): string[] {
  try {
    return testkit(store).testkitPageWrite(JSON.stringify(page));
  } catch (error) {
    throw storageError(error);
  }
}

/** One merge effect a store holds, as its push queue carries it. */
export interface AuthoredEffect {
  readonly effectId: string;
  readonly actorId: string;
  readonly table: string;
  readonly id: string;
  readonly field: string;
  readonly kind: Kind;
  readonly payload: Uint8Array;
  readonly hash: string;
  readonly intentJson: string | null;
  readonly status: string;
}

/**
 * The effects this store authored on the collaborative fields `batch` wrote, past those `seen`
 * holds, which it extends: the groups a commit authored. Needs the testkit artifact.
 */
export function authored(
  store: Store<NativeStore>,
  batch: WriteBatch,
  seen: Set<string>,
): AuthoredEffect[] {
  const fields = new Map<string, { table: string; id: string; fields: Set<string> }>();
  for (const op of [...(batch.mergeOps ?? []), ...(batch.mergeSeeds ?? [])]) {
    const key = `${op.table}\u0000${op.id}`;
    const row = fields.get(key) ?? { table: op.table, id: op.id, fields: new Set<string>() };
    row.fields.add(op.field);
    fields.set(key, row);
  }
  const effects: AuthoredEffect[] = [];
  for (const row of fields.values()) {
    let listed: string;
    try {
      listed = testkit(store).testkitMergeEffects(row.table, row.id, [...row.fields]);
    } catch (error) {
      throw storageError(error);
    }
    const parsed: Array<
      Omit<AuthoredEffect, "actorId" | "payload"> & { actorId: string | null; payload: string }
    > = JSON.parse(listed);
    for (const effect of parsed) {
      // A pulled effect names no author: only this store's own writes authored one.
      if (effect.actorId === null || seen.has(effect.effectId)) continue;
      seen.add(effect.effectId);
      effects.push({ ...effect, actorId: effect.actorId, payload: unhex(effect.payload) });
    }
  }
  return effects;
}
