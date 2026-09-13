import type { UserIdentity } from "convex/server";
import { convexToJson } from "convex/values";
import type { Value } from "convex/values";
import { canonicalJson, resultCacheKey } from "../lib/hash";
import { errorMessage } from "../lib/error";
import { getTimerTime } from "../lib/time";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import type {
  RemoteScope,
  RemoteSubscription,
  RuntimeStorageWriter,
  StoreSchema,
} from "../storage/types";
import {
  createReadAuthority,
  gateDesyncReport,
  hasLocalOptimism,
  outputAgrees,
  readDisclosure,
  reconstruct,
  UnattributableIdError,
  type CrdtFieldsByTable,
  type ReadAuthority,
} from "./cache";
import { equals, normalizeCopy } from "./codec";
import { invalidationKey } from "./components";
import type { DiagnosticEvent } from "./events";
import type { FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import {
  idPathsForArgs,
  resolveFunctionAddress,
  type FunctionRegistry,
  type RuntimeScope,
} from "./registry";
import { functionName } from "./service";
import { compareSubscription, hostedPullArgs } from "./subscription";

export type InvalidationKey = string;
export type OnUpdateCallback = (value: unknown, info?: WatchUpdateInfo) => void;
export interface WatchUpdateInfo {
  changedDocIds?: Set<string>;
}
export type OnUpdateErrorCallback = (error: unknown) => void;
export type StopOnUpdate = () => void;

export interface WatchOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: "replicated" | "remote" | "local";
  remoteScope?: boolean | (() => boolean);
}

export interface PendingNotification {
  dataOnlyDocIds: Map<InvalidationKey, Set<string>>;
  tables: Set<InvalidationKey>;
}

export interface WatchCacheCounters {
  cacheEntries: Set<string>;
  cacheServes: number;
  cacheMisses: number;
  foreignEvaluations: number;
}

export interface WatchPorts {
  allTables: ReadonlySet<InvalidationKey>;
  cacheCounters: WatchCacheCounters;
  crdtFieldsByTable: CrdtFieldsByTable;
  deferNotify(this: void, run: () => void): void;
  emit(this: void, event: DiagnosticEvent): void;
  moduleGraphHash: string;
  registry: FunctionRegistry;
  remoteEnabled: boolean;
  replicatedTables: readonly string[];
  rootScope: RuntimeScope;
  runQuery(
    this: void,
    ref: FunctionReference,
    args: Record<string, unknown>,
    tracker: ReadTracker,
    options: WatchOptions,
  ): Promise<unknown>;
  runSpan<T>(this: void, name: string, run: () => Promise<T>): Promise<T>;
  store: RuntimeStorageWriter;
  storeSchema: StoreSchema;
}

export interface WatchRegistry {
  invalidate(notification: PendingNotification): void;
  onUpdate(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: WatchOptions,
  ): StopOnUpdate;
  publishRemoteScope(): Promise<void>;
  rerunResults(keys: string[]): void;
  size(): number;
}

interface Subscriber {
  callback: OnUpdateCallback;
  onError: OnUpdateErrorCallback | undefined;
}

interface Watcher {
  key: string;
  ref: FunctionReference;
  args: Record<string, unknown>;
  options: WatchOptions;
  remoteScope: () => boolean;
  subscribers: Set<Subscriber>;
  tables: Set<InvalidationKey>;
  pendingTables: Set<InvalidationKey> | null;
  dirty: boolean;
  missed: boolean;
  last: { kind: "value"; value: unknown } | { kind: "error"; error: unknown } | undefined;
  coveredMemo: string | undefined;
  unresolved?: { key: string; skeletonHash: string; reported: boolean };
  readDocIds: Set<string>;
}

export function createWatchRegistry(ports: WatchPorts): WatchRegistry {
  const {
    allTables,
    cacheCounters,
    crdtFieldsByTable,
    deferNotify,
    emit,
    moduleGraphHash,
    registry,
    remoteEnabled,
    replicatedTables,
    rootScope,
    runQuery,
    runSpan,
    store,
    storeSchema,
  } = ports;
  const watchers = new Map<string, Watcher>();
  let notifyQueued = false;
  let pendingNotify = emptyPendingNotification();
  let remoteScopeKey: string | null = null;
  let remoteScopeVersion = 0;
  let remoteScopePublish: Promise<void> | null = null;
  let remoteScopeQueued = false;

  const rerun = (watcher: Watcher, notification?: PendingNotification): void => {
    if (!watchers.has(watcher.key)) return;
    if (watcher.pendingTables) {
      watcher.dirty = true;
      return;
    }
    void runSpan("watch.rerun", async () => {
      let tables = new Set<InvalidationKey>();
      let readDocIds = new Set<string>();
      try {
        do {
          watcher.dirty = false;
          watcher.missed = false;
          tables = new Set<InvalidationKey>();
          readDocIds = new Set<string>();
          watcher.pendingTables = tables;
          const authority: ReadAuthority | undefined =
            store.remote !== undefined && watcher.remoteScope() ? createReadAuthority() : undefined;
          try {
            const value = await runQuery(
              watcher.ref,
              watcher.args,
              {
                doc: (id) => readDocIds.add(id),
                table: (table) => tables.add(table),
                ...(authority === undefined ? {} : { authority }),
              },
              watcher.options,
            );
            if (!watchers.has(watcher.key)) return;
            const served = await serveWatch(watcher, value, authority);
            const changedDocIds = changedDocIdsForWatcher(watcher, notification);
            notification = undefined;
            watcher.tables = tables;
            watcher.readDocIds = readDocIds;
            void publishRemoteScope();
            if (watcher.last?.kind !== "value" || !equals(watcher.last.value, served.value)) {
              watcher.last = { kind: "value", value: served.value };
              if (served.cache) emitCacheServe(tables);
              for (const subscriber of watcher.subscribers) {
                callSafely(() => subscriber.callback(served.value, { changedDocIds }));
              }
            }
          } finally {
            watcher.pendingTables = null;
          }
        } while (watcher.dirty && watchers.has(watcher.key));
      } catch (error) {
        if (!watchers.has(watcher.key)) return;
        watcher.tables = tables.size ? tables : new Set(allTables);
        watcher.last = { kind: "error", error };
        for (const subscriber of watcher.subscribers) {
          if (subscriber.onError) callSafely(() => subscriber.onError?.(error));
        }
        if (watcher.dirty || watcher.missed) rerun(watcher);
      }
    });
  };

  const notify = (notification: PendingNotification): void => {
    for (const watcher of watchers.values()) {
      if (isWatcherInvalidated(watcher, notification)) rerun(watcher, notification);
      else if (watcher.pendingTables) watcher.missed = true;
    }
  };

  const flushNotify = (): void => {
    notifyQueued = false;
    const notification = pendingNotify;
    pendingNotify = emptyPendingNotification();
    if (!watchers.size || isPendingNotificationEmpty(notification)) return;
    void runSpan("watch.notify", async () => notify(notification));
  };

  const invalidate = (notification: PendingNotification): void => {
    if (isPendingNotificationEmpty(notification)) return;
    mergePendingNotification(pendingNotify, notification);
    if (notifyQueued) return;
    notifyQueued = true;
    try {
      deferNotify(flushNotify);
    } catch {
      queueMicrotask(flushNotify);
    }
  };

  const currentIdentityKey = async (): Promise<string> =>
    (await store.identity?.read())?.identityKey ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;

  const subscriptionDescriptor = async (
    watcher: Watcher,
    knownIdentity: string,
  ): Promise<({ fn: string; resultCacheKey: string } & RemoteSubscription) | undefined> => {
    const resolved = resolveFunctionAddress(watcher.ref, rootScope);
    const watched = await registry.resolve(resolved.scope, resolved.name);
    if (watched.placement === "local") return undefined;
    const subscription = await hostedPullArgs(
      store,
      idPathsForArgs(watched, watcher.args),
      watcher.args,
    );
    if (subscription === undefined) return undefined;
    const fn = functionName(watcher.ref);
    return {
      fn,
      ...subscription,
      resultCacheKey: await resultCacheKey({
        functionPath: fn,
        argsKey: canonicalJson(subscription.args),
        identity: knownIdentity,
        schemaHash: storeSchema.hash ?? "local",
        moduleGraphHash,
      }),
    };
  };

  const emitRemoteError = (error: unknown): void => {
    emit({
      at: getTimerTime(),
      attempt: 0,
      error: errorMessage(error),
      status: "error",
      type: "remote",
    });
  };

  const describeWatcher = (watcher: Watcher, identity: string) =>
    subscriptionDescriptor(watcher, identity).catch((error: unknown) => {
      emitRemoteError(error);
      return undefined;
    });

  const remoteScopeIsIdle = (): boolean =>
    !remoteEnabled &&
    remoteScopeKey === null &&
    ![...watchers.values()].some((watcher) => watcher.remoteScope());

  const publishRemoteScopeOnce = async (): Promise<void> => {
    const remote = store.remote;
    if (remote === undefined || remoteScopeIsIdle()) return;
    const version = ++remoteScopeVersion;
    try {
      const scopeWatchers = [...watchers.values()].filter((watcher) => watcher.remoteScope());
      const identity = await currentIdentityKey();
      const resolved = await Promise.all(
        scopeWatchers.map((watcher) => describeWatcher(watcher, identity)),
      );
      if (version !== remoteScopeVersion) return;
      const unique = new Map<string, NonNullable<(typeof resolved)[number]>>();
      for (const subscription of resolved) {
        if (subscription !== undefined) unique.set(canonicalJson(subscription), subscription);
      }
      const scope: RemoteScope = { subscriptions: [...unique.values()].sort(compareSubscription) };
      const key = canonicalJson(scope);
      if (key === remoteScopeKey) return;
      const previousKey = remoteScopeKey;
      remoteScopeKey = key;
      await remote.scope.write(scope).catch((error) => {
        if (remoteScopeKey === key) remoteScopeKey = previousKey;
        emitRemoteError(error);
      });
    } catch (error) {
      if (version !== remoteScopeVersion) return;
      emitRemoteError(error);
    }
  };

  const publishRemoteScope = (): Promise<void> => {
    if (remoteScopePublish) {
      remoteScopeQueued = true;
      return remoteScopePublish;
    }
    const drain = async (): Promise<void> => {
      do {
        remoteScopeQueued = false;
        await publishRemoteScopeOnce();
      } while (remoteScopeQueued);
    };
    const publish = drain().finally(() => {
      if (remoteScopePublish === publish) remoteScopePublish = null;
    });
    remoteScopePublish = publish;
    return publish;
  };

  const serveWatch = async (
    watcher: Watcher,
    value: unknown,
    authority: ReadAuthority | undefined,
  ): Promise<{ value: unknown; cache: boolean }> => {
    if (authority === undefined) return { value, cache: false };
    if (watcher.coveredMemo !== undefined && !authority.foreign && authority.misses.size === 0) {
      return { value, cache: false };
    }
    const identity = await currentIdentityKey();
    const key = (await describeWatcher(watcher, identity))?.resultCacheKey;
    const entry = key === undefined ? undefined : await store.result?.read(key);
    if (!entry) {
      if (authority.foreign || authority.misses.size > 0) {
        cacheCounters.foreignEvaluations += 1;
        cacheCounters.cacheMisses += 1;
      }
      return { value, cache: false };
    }
    const disclosure = await readDisclosure(entry, store);
    const foreign =
      authority.foreign || [...authority.misses].some((id) => !disclosure.deletedMembers.has(id));
    if (foreign) cacheCounters.foreignEvaluations += 1;
    watcher.coveredMemo =
      disclosure.members.size > 0 && disclosure.covered ? entry.skeletonHash : undefined;
    const outputIds = collectVisibleDocIds(value);
    const stands = disclosure.covered ? outputAgrees : hasLocalOptimism;
    const defer = foreign || !(await stands(disclosure, outputIds, store, crdtFieldsByTable));
    if (!defer) return { value, cache: false };
    cacheCounters.cacheEntries.add(entry.key);
    cacheCounters.cacheServes += 1;
    try {
      const resolved = resolveFunctionAddress(watcher.ref, rootScope);
      const watched = await registry.resolve(resolved.scope, resolved.name);
      const reconstructed = await reconstruct(entry, store, {
        tables: replicatedTables,
        returns: watched.returns ?? watched.returnsJson,
      });
      watcher.unresolved = undefined;
      return { value: reconstructed, cache: true };
    } catch (error) {
      if (error instanceof UnattributableIdError) return { value, cache: false };
      if (!gateDesyncReport(watcher, entry)) return { value, cache: false };
      emit({
        at: getTimerTime(),
        attempt: 0,
        error: `EMBEDDED_DESYNC: ${errorMessage(error)}`,
        status: "error",
        type: "remote",
      });
      return { value, cache: false };
    }
  };

  const emitCacheServe = (tables: Set<InvalidationKey>): void => {
    emit({
      at: getTimerTime(),
      changedTables: [...tables],
      deletes: [],
      source: "cache",
      type: "data",
      docWrites: [],
    });
  };

  async function rerunResultWatchers(keys: string[]): Promise<void> {
    if (!keys.length) return;
    const wanted = new Set(keys);
    const remoteWatchers = [...watchers.values()].filter((watcher) => watcher.remoteScope());
    if (!remoteWatchers.length) return;
    const identity = await currentIdentityKey();
    await Promise.all(
      remoteWatchers.map(async (watcher) => {
        if (!watchers.has(watcher.key)) return;
        const key = (await describeWatcher(watcher, identity))?.resultCacheKey;
        if (key !== undefined && wanted.has(key)) rerun(watcher);
      }),
    );
  }

  async function deleteWatchResult(watcher: Watcher): Promise<void> {
    if (store.remote === undefined || !watcher.remoteScope() || store.result === undefined) return;
    try {
      const identity = await currentIdentityKey();
      const key = (await subscriptionDescriptor(watcher, identity))?.resultCacheKey;
      if (key === undefined || watchers.has(watcher.key)) return;
      const live = await Promise.all(
        [...watchers.values()].map(async (other) =>
          other.remoteScope()
            ? (await subscriptionDescriptor(other, identity))?.resultCacheKey
            : undefined,
        ),
      );
      if (live.includes(key)) return;
      await store.result.delete(key);
    } catch {}
  }

  return {
    invalidate,
    onUpdate(ref, args, callback, onError, options = {}) {
      const detached = normalizeCopy(args) as Record<string, unknown>;
      const key = watchKey(functionName(ref), { ...detached, __auth: options.auth ?? null });
      const subscriber: Subscriber = { callback, onError };
      const remoteScope = remoteScopePredicate(options.remoteScope, remoteEnabled);
      let watcher = watchers.get(key);
      if (watcher) {
        watcher.subscribers.add(subscriber);
        if (watcher.last) {
          queueMicrotask(() => {
            if (!watcher?.subscribers.has(subscriber)) return;
            const last = watcher.last;
            if (!last) return;
            if (last.kind === "value") callSafely(() => subscriber.callback(last.value));
            else if (subscriber.onError) callSafely(() => subscriber.onError?.(last.error));
          });
        }
      } else {
        watcher = {
          key,
          ref,
          args: detached,
          options,
          remoteScope,
          subscribers: new Set([subscriber]),
          tables: new Set(),
          pendingTables: null,
          dirty: false,
          missed: false,
          last: undefined,
          coveredMemo: undefined,
          readDocIds: new Set(),
        };
        watchers.set(key, watcher);
        rerun(watcher);
      }
      return () => {
        watcher.subscribers.delete(subscriber);
        if (!watcher.subscribers.size) {
          watchers.delete(key);
          void deleteWatchResult(watcher);
          void publishRemoteScope();
        }
      };
    },
    publishRemoteScope,
    rerunResults(keys) {
      void rerunResultWatchers(keys);
    },
    size: () => watchers.size,
  };
}

function watchKey(name: string, args: Record<string, unknown>): string {
  return JSON.stringify({ name, args: convexToJson(args as Value) });
}

function remoteScopePredicate(
  remoteScope: WatchOptions["remoteScope"],
  hosted: boolean,
): () => boolean {
  if (typeof remoteScope === "function") return remoteScope;
  return () => remoteScope ?? hosted;
}

function emptyPendingNotification(): PendingNotification {
  return { dataOnlyDocIds: new Map(), tables: new Set() };
}

function isPendingNotificationEmpty(notification: PendingNotification): boolean {
  return notification.tables.size === 0 && notification.dataOnlyDocIds.size === 0;
}

function mergePendingNotification(target: PendingNotification, source: PendingNotification): void {
  for (const table of source.tables) {
    target.tables.add(table);
    target.dataOnlyDocIds.delete(table);
  }
  for (const [table, ids] of source.dataOnlyDocIds) {
    if (target.tables.has(table)) continue;
    let targetIds = target.dataOnlyDocIds.get(table);
    if (!targetIds) {
      targetIds = new Set<string>();
      target.dataOnlyDocIds.set(table, targetIds);
    }
    for (const id of ids) targetIds.add(id);
  }
}

function isWatcherInvalidated(watcher: Watcher, notification: PendingNotification): boolean {
  const readTables = watcher.pendingTables ?? watcher.tables;
  if (intersects(readTables, notification.tables)) return true;
  for (const [table, ids] of notification.dataOnlyDocIds) {
    if (!readTables.has(table)) continue;
    if (watcher.pendingTables) return true;
    for (const id of ids) if (watcher.readDocIds.has(id)) return true;
  }
  return false;
}

function changedDocIdsForWatcher(
  watcher: Watcher,
  notification: PendingNotification | undefined,
): Set<string> | undefined {
  if (notification === undefined || watcher.dirty) return undefined;
  if (intersects(watcher.tables, notification.tables)) return undefined;
  let changed: Set<string> | undefined;
  for (const [table, ids] of notification.dataOnlyDocIds) {
    if (!watcher.tables.has(table)) continue;
    for (const id of ids) {
      if (!watcher.readDocIds.has(id)) continue;
      changed ??= new Set();
      changed.add(id);
    }
  }
  return changed;
}

function intersects(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  for (const value of a) if (b.has(value)) return true;
  return false;
}

function collectVisibleDocIds(value: unknown): Set<string> {
  const out = new Set<string>();
  const seen = new WeakSet<object>();
  const walk = (entry: unknown): void => {
    if (entry === null || typeof entry !== "object" || seen.has(entry)) return;
    seen.add(entry);
    if (Array.isArray(entry)) {
      for (const item of entry) walk(item);
      return;
    }
    const record = entry as Record<string, unknown>;
    if (typeof record._id === "string") out.add(record._id);
    for (const item of Object.values(record)) walk(item);
  };
  walk(value);
  return out;
}

export function scopedTracker(
  scope: RuntimeScope,
  tracker: ReadTracker | undefined,
): ReadTracker | undefined {
  if (!tracker) return undefined;
  return {
    doc: (id) => tracker.doc?.(id),
    table: (table) => tracker.table(invalidationKey(scope.instancePath, table)),
    range: (range, members, memberHashes, membersHash, version) =>
      tracker.range?.(range, members, memberHashes, membersHash, version),
    point: (base) => tracker.point?.(base),
    ...(tracker.authority === undefined ? {} : { authority: tracker.authority }),
  };
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
