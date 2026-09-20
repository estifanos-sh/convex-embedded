import { record } from "../lib/record";
import type { UserIdentity } from "convex/server";
import { canonicalJson, resultCacheKey } from "../lib/hash";
import { errorMessage } from "../lib/error";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import type { RemoteScope, RemoteSubscription } from "../storage/types";
import {
  createReadAuthority,
  gateDesyncReport,
  hasLocalOptimism,
  outputAgrees,
  readDisclosure,
  reconstruct,
  UnattributableIdError,
  type ReadAuthority,
} from "./cache";
import { callSafely } from "./call";
import { Change } from "./change";
import { checkObject, equals, jsonValue } from "./codec";
import { invalidationKey } from "./components";
import { changeSpan, type CommitSource, type Core, type InvalidationKey, type Stop } from "./core";
import type { RawDoc } from "./doc";
import type { QueryExecutor } from "./execute";
import type { FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import { idPathsForArgs, resolveFunctionAddress, type RuntimeScope } from "./registry";
import { functionName } from "./service";
import { compareSubscription, hostedPullArgs } from "./subscription";

export type OnUpdateCallback = (value: unknown, info?: WatchUpdateInfo) => void;
export interface WatchUpdateInfo {
  changedDocIds?: Set<string>;
}
export type OnUpdateErrorCallback = (error: unknown) => void;
export type StopOnUpdate = Stop;

export interface WatchOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: "replicated" | "remote" | "local";
  remoteScope?: boolean | (() => boolean);
}

export type ChangeListener = (change: Change, source: CommitSource) => void;

export interface Watch {
  readonly size: number;
  open(
    this: void,
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: WatchOptions,
  ): Stop;
  invalidate(this: void, change: Change, source?: CommitSource): void;
  /** Hears every change handed to `invalidate`, before the watchers are notified. */
  subscribe(this: void, listener: ChangeListener): Stop;
  publish(this: void): Promise<void>;
  rerun(this: void, keys: string[]): void;
}

interface Subscriber {
  callback: OnUpdateCallback;
  onError: OnUpdateErrorCallback | undefined;
}

type Matcher = (doc: RawDoc) => boolean;

/**
 * The read set one evaluation of a watched query produced, keyed by invalidation key. A table
 * read wholesale reruns on any row of it; a point read reruns on that row; an index-bounded scan
 * reruns when a written row's after image falls inside its bounds.
 */
class Reads implements ReadTracker {
  readonly whole = new Set<InvalidationKey>();
  readonly docs = new Map<InvalidationKey, Set<string>>();
  readonly scans = new Map<InvalidationKey, Matcher[]>();
  authority: ReadAuthority | undefined;

  table(key: InvalidationKey): void {
    this.whole.add(key);
  }

  doc(key: InvalidationKey, id: string): void {
    let ids = this.docs.get(key);
    if (!ids) {
      ids = new Set();
      this.docs.set(key, ids);
    }
    ids.add(id);
  }

  scan(key: InvalidationKey, match: Matcher): void {
    let matchers = this.scans.get(key);
    if (!matchers) {
      matchers = [];
      this.scans.set(key, matchers);
    }
    matchers.push(match);
  }

  get tables(): Set<InvalidationKey> {
    return new Set([...this.whole, ...this.docs.keys(), ...this.scans.keys()]);
  }

  touches(key: InvalidationKey): boolean {
    return this.whole.has(key) || this.docs.has(key) || this.scans.has(key);
  }

  hit(change: Change): boolean {
    for (const key of change.tables) if (this.touches(key)) return true;
    for (const [key, rows] of change.rows) {
      if (this.whole.has(key)) return true;
      const ids = this.docs.get(key);
      const matchers = this.scans.get(key);
      if (ids === undefined && matchers === undefined) continue;
      for (const [id, doc] of rows) {
        if (ids?.has(id)) return true;
        if (doc !== undefined && matchers?.some((match) => match(doc))) return true;
      }
    }
    return false;
  }

  /** The changed rows this read set already held, or `undefined` when the result's shape may move. */
  changed(change: Change): Set<string> | undefined {
    for (const key of change.tables) if (this.touches(key)) return undefined;
    let out: Set<string> | undefined;
    for (const [key, rows] of change.rows) {
      if (this.whole.has(key)) return undefined;
      const ids = this.docs.get(key);
      const matchers = this.scans.get(key);
      for (const [id, doc] of rows) {
        if (ids?.has(id)) {
          out ??= new Set();
          out.add(id);
        } else if (doc !== undefined && matchers?.some((match) => match(doc))) return undefined;
      }
    }
    return out;
  }
}

class Watcher {
  readonly subscribers: Set<Subscriber>;
  reads = new Reads();
  pending: Reads | null = null;
  dirty = false;
  missed = false;
  last: { kind: "value"; value: unknown } | { kind: "error"; error: unknown } | undefined;
  coveredMemo: string | undefined;
  unresolved?: { key: string; skeletonHash: string; reported: boolean };

  constructor(
    readonly key: string,
    readonly ref: FunctionReference,
    readonly args: Record<string, unknown>,
    readonly options: WatchOptions,
    readonly remoteScope: () => boolean,
    subscriber: Subscriber,
  ) {
    this.subscribers = new Set([subscriber]);
  }

  // A rerun in flight has an incomplete read set, so any touched table counts as a hit.
  hit(change: Change): boolean {
    if (this.pending === null) return this.reads.hit(change);
    for (const key of change.tables) if (this.pending.touches(key)) return true;
    for (const key of change.rows.keys()) if (this.pending.touches(key)) return true;
    return false;
  }
}

export function createWatch(core: Core, query: QueryExecutor): Watch {
  const { store } = core;
  const watchers = new Map<string, Watcher>();
  const changeListeners = new Set<ChangeListener>();
  let notifyQueued = false;
  let pendingChange = new Change();
  let remoteScopeKey: string | null = null;
  let remoteScopeVersion = 0;
  let remoteScopePublish: Promise<void> | null = null;
  let remoteScopeQueued = false;

  const rerun = (watcher: Watcher, change?: Change): void => {
    if (!watchers.has(watcher.key)) return;
    if (watcher.pending) {
      watcher.dirty = true;
      return;
    }
    void core.trace.span("watch.rerun", { watch: watcher.key }, async () => {
      let reads = new Reads();
      try {
        do {
          watcher.dirty = false;
          watcher.missed = false;
          reads = new Reads();
          watcher.pending = reads;
          if (store.remote !== undefined && watcher.remoteScope()) {
            reads.authority = createReadAuthority();
          }
          try {
            const value = await query.run(watcher.ref, watcher.args, {
              ...watcher.options,
              tracker: reads,
            });
            if (!watchers.has(watcher.key)) return;
            const served = await serve(watcher, value, reads.authority);
            const changedDocIds =
              change && !watcher.dirty ? watcher.reads.changed(change) : undefined;
            change = undefined;
            watcher.reads = reads;
            void publish();
            if (watcher.last?.kind !== "value" || !equals(watcher.last.value, served.value)) {
              watcher.last = { kind: "value", value: served.value };
              if (served.cache) emitCacheServe(reads.tables);
              for (const subscriber of watcher.subscribers) {
                callSafely(() => subscriber.callback(served.value, { changedDocIds }));
              }
            }
          } finally {
            watcher.pending = null;
          }
        } while (watcher.dirty && watchers.has(watcher.key));
      } catch (error) {
        if (!watchers.has(watcher.key)) return;
        if (reads.tables.size === 0) for (const key of core.tables) reads.table(key);
        watcher.reads = reads;
        watcher.last = { kind: "error", error };
        for (const subscriber of watcher.subscribers) {
          if (subscriber.onError) callSafely(() => subscriber.onError?.(error));
        }
        if (watcher.dirty || watcher.missed) rerun(watcher);
      }
    });
  };

  const notify = (change: Change): void => {
    for (const watcher of watchers.values()) {
      if (watcher.hit(change)) rerun(watcher, change);
      else if (watcher.pending) watcher.missed = true;
    }
  };

  const flush = (): void => {
    notifyQueued = false;
    const change = pendingChange;
    pendingChange = new Change();
    if (!watchers.size || change.empty) return;
    void core.trace.span("watch.notify", {}, async () => notify(change));
  };

  const invalidate = (change: Change, source: CommitSource = "local"): void => {
    if (change.empty) return;
    for (const listener of Array.from(changeListeners)) callSafely(() => listener(change, source));
    pendingChange.add(change);
    if (notifyQueued) return;
    notifyQueued = true;
    try {
      core.defer(flush);
    } catch {
      queueMicrotask(flush);
    }
  };

  const identityKey = async (): Promise<string> =>
    (await store.identity?.read())?.identityKey ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;

  const descriptor = async (
    watcher: Watcher,
    identity: string,
  ): Promise<({ fn: string; resultCacheKey: string } & RemoteSubscription) | undefined> => {
    const resolved = resolveFunctionAddress(watcher.ref, core.scope);
    const watched = await core.registry.resolve(resolved.scope, resolved.name);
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
        identity,
        schemaHash: core.schema.hash ?? "local",
        moduleGraphHash: core.moduleGraphHash,
      }),
    };
  };

  const emitRemoteError = (error: unknown): void => {
    core.trace.close(core.trace.open("remote.scope", {}), error);
  };

  const describe = (watcher: Watcher, identity: string) =>
    descriptor(watcher, identity).catch((error: unknown) => {
      emitRemoteError(error);
      return undefined;
    });

  const remoteScopeIdle = (): boolean =>
    !core.remoteEnabled &&
    remoteScopeKey === null &&
    ![...watchers.values()].some((watcher) => watcher.remoteScope());

  const publishOnce = async (): Promise<void> => {
    const remote = store.remote;
    if (remote === undefined || remoteScopeIdle()) return;
    const version = ++remoteScopeVersion;
    try {
      const scoped = [...watchers.values()].filter((watcher) => watcher.remoteScope());
      const identity = await identityKey();
      const resolved = await Promise.all(scoped.map((watcher) => describe(watcher, identity)));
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

  const publish = (): Promise<void> => {
    if (remoteScopePublish) {
      remoteScopeQueued = true;
      return remoteScopePublish;
    }
    const drain = async (): Promise<void> => {
      do {
        remoteScopeQueued = false;
        await publishOnce();
      } while (remoteScopeQueued);
    };
    const running = drain().finally(() => {
      if (remoteScopePublish === running) remoteScopePublish = null;
    });
    remoteScopePublish = running;
    return running;
  };

  const serve = async (
    watcher: Watcher,
    value: unknown,
    authority: ReadAuthority | undefined,
  ): Promise<{ value: unknown; cache: boolean }> => {
    if (authority === undefined) return { value, cache: false };
    if (watcher.coveredMemo !== undefined && !authority.foreign && authority.misses.size === 0) {
      return { value, cache: false };
    }
    const identity = await identityKey();
    const key = (await describe(watcher, identity))?.resultCacheKey;
    const entry = key === undefined ? undefined : await store.result?.read(key);
    if (!entry) {
      if (authority.foreign || authority.misses.size > 0) {
        core.cache.foreign += 1;
        core.cache.misses += 1;
      }
      return { value, cache: false };
    }
    const disclosure = await readDisclosure(entry, store);
    const foreign =
      authority.foreign || [...authority.misses].some((id) => !disclosure.deletedMembers.has(id));
    if (foreign) core.cache.foreign += 1;
    watcher.coveredMemo =
      disclosure.members.size > 0 && disclosure.covered ? entry.skeletonHash : undefined;
    const outputIds = visibleDocIds(value);
    const stands = disclosure.covered ? outputAgrees : hasLocalOptimism;
    const defer = foreign || !(await stands(disclosure, outputIds, store, core.mergeFields));
    if (!defer) return { value, cache: false };
    core.cache.entries.add(entry.key);
    core.cache.serves += 1;
    try {
      const resolved = resolveFunctionAddress(watcher.ref, core.scope);
      const watched = await core.registry.resolve(resolved.scope, resolved.name);
      const reconstructed = await reconstruct(entry, store, {
        tables: core.replicated,
        returns: watched.returnsJson,
      });
      watcher.unresolved = undefined;
      return { value: reconstructed, cache: true };
    } catch (error) {
      if (error instanceof UnattributableIdError) return { value, cache: false };
      if (!gateDesyncReport(watcher, entry)) return { value, cache: false };
      core.trace.close(
        core.trace.open("cache.serve", {}),
        `EMBEDDED_DESYNC: ${errorMessage(error)}`,
      );
      return { value, cache: false };
    }
  };

  const emitCacheServe = (tables: Set<InvalidationKey>): void => {
    changeSpan(core.trace, "cache", [...tables]);
  };

  async function rerunResults(keys: string[]): Promise<void> {
    if (!keys.length) return;
    const wanted = new Set(keys);
    const remoteWatchers = [...watchers.values()].filter((watcher) => watcher.remoteScope());
    if (!remoteWatchers.length) return;
    const identity = await identityKey();
    await Promise.all(
      remoteWatchers.map(async (watcher) => {
        if (!watchers.has(watcher.key)) return;
        const key = (await describe(watcher, identity))?.resultCacheKey;
        if (key !== undefined && wanted.has(key)) rerun(watcher);
      }),
    );
  }

  async function deleteResult(watcher: Watcher): Promise<void> {
    if (store.remote === undefined || !watcher.remoteScope() || store.result === undefined) return;
    try {
      const identity = await identityKey();
      const key = (await descriptor(watcher, identity))?.resultCacheKey;
      if (key === undefined || watchers.has(watcher.key)) return;
      const live = await Promise.all(
        [...watchers.values()].map(async (other) =>
          other.remoteScope() ? (await descriptor(other, identity))?.resultCacheKey : undefined,
        ),
      );
      if (live.includes(key)) return;
      await store.result.delete(key);
    } catch {}
  }

  return {
    get size() {
      return watchers.size + changeListeners.size;
    },
    invalidate,
    subscribe(listener) {
      changeListeners.add(listener);
      return () => {
        changeListeners.delete(listener);
      };
    },
    open(ref, args, callback, onError, options = {}) {
      const detached = checkObject(args);
      const key = watchKey(functionName(ref), { ...detached, __auth: options.auth ?? null });
      const subscriber: Subscriber = { callback, onError };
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
        watcher = new Watcher(
          key,
          ref,
          detached,
          options,
          remoteScopePredicate(options.remoteScope, core.remoteEnabled),
          subscriber,
        );
        watchers.set(key, watcher);
        rerun(watcher);
      }
      return () => {
        watcher.subscribers.delete(subscriber);
        if (!watcher.subscribers.size) {
          watchers.delete(key);
          void deleteResult(watcher);
          void publish();
        }
      };
    },
    publish,
    rerun(keys) {
      void rerunResults(keys);
    },
  };
}

function watchKey(name: string, args: Record<string, unknown>): string {
  return JSON.stringify({ name, args: jsonValue(args) });
}

function remoteScopePredicate(
  remoteScope: WatchOptions["remoteScope"],
  hosted: boolean,
): () => boolean {
  if (typeof remoteScope === "function") return remoteScope;
  return () => remoteScope ?? hosted;
}

function visibleDocIds(value: unknown): Set<string> {
  const out = new Set<string>();
  const seen = new WeakSet<object>();
  const walk = (entry: unknown): void => {
    if (entry === null || typeof entry !== "object" || seen.has(entry)) return;
    seen.add(entry);
    if (Array.isArray(entry)) {
      for (const item of entry) walk(item);
      return;
    }
    const fields = record(entry) ?? {};
    if (typeof fields._id === "string") out.add(fields._id);
    for (const item of Object.values(fields)) walk(item);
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
    doc: (table, id) => tracker.doc?.(invalidationKey(scope.instancePath, table), id),
    table: (table) => tracker.table(invalidationKey(scope.instancePath, table)),
    scan: (table, match) => tracker.scan?.(invalidationKey(scope.instancePath, table), match),
    range: (range, members, memberHashes, membersHash, version) =>
      tracker.range?.(range, members, memberHashes, membersHash, version),
    point: (base) => tracker.point?.(base),
    ...(tracker.authority === undefined ? {} : { authority: tracker.authority }),
  };
}
