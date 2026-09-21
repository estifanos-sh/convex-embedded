import { record } from "../lib/record";
import { Signal } from "../lib/signal";
import type { UserIdentity } from "convex/server";
import { canonicalJson, resultCacheKey } from "../lib/hash";
import { errorMessage } from "../lib/error";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import type { RemoteScope, RemoteSubscription } from "../storage/types";
import {
  gateDesyncReport,
  hasLocalOptimism,
  outputAgrees,
  readDisclosure,
  reconstruct,
  ReadAuthority,
  UnattributableIdError,
} from "./cache";
import { callSafely } from "./call";
import { Change, type Commit, type CommitSource } from "./change";
import { checkObject, equals, jsonValue } from "./codec";
import { invalidationKey } from "./components";
import { changeSpan, type Core, type InvalidationKey, type Stop } from "./core";
import type { RawDoc } from "./doc";
import type { Queries } from "./execute";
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
  inflight: Reads | null = null;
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
    if (this.inflight === null) return this.reads.hit(change);
    for (const key of change.tables) if (this.inflight.touches(key)) return true;
    for (const key of change.rows.keys()) if (this.inflight.touches(key)) return true;
    return false;
  }
}

/**
 * The watched queries and what invalidates them. Every change handed to `invalidate` is published
 * on `changes` before the watchers hit by it rerun; a remote runtime's scope of hosted
 * subscriptions is republished whenever the set of remote-scoped watchers moves.
 */
export class Watch {
  /** Every change that reached the store, with its source; local mechanics, never public. */
  readonly changes = new Signal<Commit>({ change: new Change(), source: "local" });
  private readonly watchers = new Map<string, Watcher>();
  private notifyQueued = false;
  private queued = new Change();
  private remoteScopeKey: string | null = null;
  private remoteScopeVersion = 0;
  private remoteScopePublish: Promise<void> | null = null;
  private remoteScopeQueued = false;

  constructor(
    private readonly core: Core,
    private readonly query: Queries,
  ) {}

  /** Whether any watcher or change listener would see a commit's rows. */
  get observed(): boolean {
    return this.watchers.size > 0 || this.changes.observed;
  }

  open(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options: WatchOptions = {},
  ): Stop {
    const { watchers } = this;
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
        remoteScopePredicate(options.remoteScope, this.core.remoteEnabled),
        subscriber,
      );
      watchers.set(key, watcher);
      this.rerun(watcher);
    }
    return () => {
      watcher.subscribers.delete(subscriber);
      if (!watcher.subscribers.size) {
        watchers.delete(key);
        void this.deleteResult(watcher);
        void this.publish();
      }
    };
  }

  invalidate(change: Change, source: CommitSource = "local"): void {
    if (change.empty) return;
    this.changes.write({ change, source });
    this.queued.add(change);
    if (this.notifyQueued) return;
    this.notifyQueued = true;
    try {
      this.core.defer(() => this.flush());
    } catch {
      queueMicrotask(() => this.flush());
    }
  }

  publish(): Promise<void> {
    if (this.remoteScopePublish) {
      this.remoteScopeQueued = true;
      return this.remoteScopePublish;
    }
    const drain = async (): Promise<void> => {
      do {
        this.remoteScopeQueued = false;
        await this.publishOnce();
      } while (this.remoteScopeQueued);
    };
    const running = drain().finally(() => {
      if (this.remoteScopePublish === running) this.remoteScopePublish = null;
    });
    this.remoteScopePublish = running;
    return running;
  }

  private rerun(watcher: Watcher, change?: Change): void {
    const { core, query, watchers } = this;
    if (!watchers.has(watcher.key)) return;
    if (watcher.inflight) {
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
          watcher.inflight = reads;
          if (core.store.remote !== undefined && watcher.remoteScope()) {
            reads.authority = new ReadAuthority();
          }
          try {
            const value = await query.run(watcher.ref, watcher.args, {
              ...watcher.options,
              tracker: reads,
            });
            if (!watchers.has(watcher.key)) return;
            const served = await this.serve(watcher, value, reads.authority);
            const changedDocIds =
              change && !watcher.dirty ? watcher.reads.changed(change) : undefined;
            change = undefined;
            watcher.reads = reads;
            void this.publish();
            if (watcher.last?.kind !== "value" || !equals(watcher.last.value, served.value)) {
              watcher.last = { kind: "value", value: served.value };
              if (served.cache) changeSpan(core.trace, "cache", [...reads.tables]);
              for (const subscriber of watcher.subscribers) {
                callSafely(() => subscriber.callback(served.value, { changedDocIds }));
              }
            }
          } finally {
            watcher.inflight = null;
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
        if (watcher.dirty || watcher.missed) this.rerun(watcher);
      }
    });
  }

  private flush(): void {
    this.notifyQueued = false;
    const change = this.queued;
    this.queued = new Change();
    if (!this.watchers.size || change.empty) return;
    void this.core.trace.span("watch.notify", {}, async () => {
      for (const watcher of this.watchers.values()) {
        if (watcher.hit(change)) this.rerun(watcher, change);
        else if (watcher.inflight) watcher.missed = true;
      }
    });
  }

  private async identityKey(): Promise<string> {
    return (
      (await this.core.store.identity?.read())?.identityKey ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY
    );
  }

  private async descriptor(
    watcher: Watcher,
    identity: string,
  ): Promise<({ fn: string; resultCacheKey: string } & RemoteSubscription) | undefined> {
    const { core } = this;
    const resolved = resolveFunctionAddress(watcher.ref, core.scope);
    const watched = await core.registry.resolve(resolved.scope, resolved.name);
    if (watched.placement === "local") return undefined;
    const subscription = await hostedPullArgs(
      core.store,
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
  }

  private remoteError(error: unknown): void {
    const { trace } = this.core;
    trace.close(trace.open("remote.scope", {}), error);
  }

  private describe(watcher: Watcher, identity: string) {
    return this.descriptor(watcher, identity).catch((error: unknown) => {
      this.remoteError(error);
      return undefined;
    });
  }

  private get remoteScopeIdle(): boolean {
    return (
      !this.core.remoteEnabled &&
      this.remoteScopeKey === null &&
      ![...this.watchers.values()].some((watcher) => watcher.remoteScope())
    );
  }

  private async publishOnce(): Promise<void> {
    const remote = this.core.store.remote;
    if (remote === undefined || this.remoteScopeIdle) return;
    const version = ++this.remoteScopeVersion;
    try {
      const scoped = [...this.watchers.values()].filter((watcher) => watcher.remoteScope());
      const identity = await this.identityKey();
      const resolved = await Promise.all(scoped.map((watcher) => this.describe(watcher, identity)));
      if (version !== this.remoteScopeVersion) return;
      const unique = new Map<string, NonNullable<(typeof resolved)[number]>>();
      for (const subscription of resolved) {
        if (subscription !== undefined) unique.set(canonicalJson(subscription), subscription);
      }
      const scope: RemoteScope = { subscriptions: [...unique.values()].sort(compareSubscription) };
      const key = canonicalJson(scope);
      if (key === this.remoteScopeKey) return;
      const previousKey = this.remoteScopeKey;
      this.remoteScopeKey = key;
      await remote.scope.write(scope).catch((error) => {
        if (this.remoteScopeKey === key) this.remoteScopeKey = previousKey;
        this.remoteError(error);
      });
    } catch (error) {
      if (version !== this.remoteScopeVersion) return;
      this.remoteError(error);
    }
  }

  private async serve(
    watcher: Watcher,
    value: unknown,
    authority: ReadAuthority | undefined,
  ): Promise<{ value: unknown; cache: boolean }> {
    const { core } = this;
    const { store } = core;
    if (authority === undefined) return { value, cache: false };
    if (watcher.coveredMemo !== undefined && !authority.foreign && authority.misses.size === 0) {
      return { value, cache: false };
    }
    const identity = await this.identityKey();
    const key = (await this.describe(watcher, identity))?.resultCacheKey;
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
  }

  /** Reruns the remote-scoped watchers whose hosted result keys are in `keys`. */
  async rerunResults(keys: string[]): Promise<void> {
    if (!keys.length) return;
    const wanted = new Set(keys);
    const remoteWatchers = [...this.watchers.values()].filter((watcher) => watcher.remoteScope());
    if (!remoteWatchers.length) return;
    const identity = await this.identityKey();
    await Promise.all(
      remoteWatchers.map(async (watcher) => {
        if (!this.watchers.has(watcher.key)) return;
        const key = (await this.describe(watcher, identity))?.resultCacheKey;
        if (key !== undefined && wanted.has(key)) this.rerun(watcher);
      }),
    );
  }

  private async deleteResult(watcher: Watcher): Promise<void> {
    const { store } = this.core;
    if (store.remote === undefined || !watcher.remoteScope() || store.result === undefined) return;
    try {
      const identity = await this.identityKey();
      const key = (await this.descriptor(watcher, identity))?.resultCacheKey;
      if (key === undefined || this.watchers.has(watcher.key)) return;
      const live = await Promise.all(
        [...this.watchers.values()].map(async (other) =>
          other.remoteScope()
            ? (await this.descriptor(other, identity))?.resultCacheKey
            : undefined,
        ),
      );
      if (live.includes(key)) return;
      await store.result.delete(key);
    } catch {}
  }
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
