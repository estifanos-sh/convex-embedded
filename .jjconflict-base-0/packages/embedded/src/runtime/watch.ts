import { Value } from "./value";
import { record } from "../lib/record";
import { Signal } from "../lib/signal";
import { canonicalJson, hashValue } from "../lib/hash";
import { errorMessage } from "../lib/error";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import type { RemoteScope, RemoteSubscription, ResultEntry, StoredDoc } from "../storage/types";
import { ReadAuthority, Retained, UnattributableIdError } from "./cache";
import { Change, type Commit, type CommitSource } from "./change";
import type { Core, InvalidationKey, Stop } from "./core";
import type { Queries, RunOptions } from "./execute";
import type { FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import { functionName } from "./service";
import { hostedPullArgs } from "./subscription";

export type OnUpdateCallback = (value: unknown, info?: WatchUpdateInfo) => void;
export interface WatchUpdateInfo {
  changedDocIds?: Set<string>;
}
export type OnUpdateErrorCallback = (error: unknown) => void;
export type StopOnUpdate = Stop;

interface Subscriber {
  callback: OnUpdateCallback;
  onError: OnUpdateErrorCallback | undefined;
}

type Matcher = (doc: StoredDoc) => boolean;

type Descriptor = { fn: string; resultCacheKey: string } & RemoteSubscription;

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

  /**
   * The changed rows this read set already held: `undefined` when the result's shape may move,
   * empty when nothing it read changed.
   */
  changed(change: Change): Set<string> | undefined {
    for (const key of change.tables) if (this.touches(key)) return undefined;
    const out = new Set<string>();
    for (const [key, rows] of change.rows) {
      if (this.whole.has(key)) return undefined;
      const ids = this.docs.get(key);
      const matchers = this.scans.get(key);
      for (const [id, doc] of rows) {
        if (ids?.has(id)) out.add(id);
        else if (doc !== undefined && matchers?.some((match) => match(doc))) return undefined;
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
  /**
   * The hosted subscription last formed for this watcher under `identity`. A resolved one reads only
   * mapped ids, which only a remote change or a forced refresh can move, so a local turn reuses it;
   * one still waiting on an unmapped id is never kept, because a push acknowledgement maps it
   * without any change reaching the watchers.
   */
  described?: { identity: string; descriptor: Descriptor | undefined; canonical?: string };

  readonly remoteScope: () => boolean;

  constructor(
    readonly key: string,
    readonly ref: FunctionReference,
    readonly args: Record<string, unknown>,
    readonly options: RunOptions,
    hosted: boolean,
    subscriber: Subscriber,
  ) {
    this.remoteScope = options.remoteScope ?? (() => hosted);
    this.subscribers = new Set([subscriber]);
  }

  // A rerun in flight has an incomplete read set, so any touched table counts as a hit.
  hit(change: Change): boolean {
    if (this.inflight === null) return this.reads.changed(change)?.size !== 0;
    for (const key of change.tables) if (this.inflight.touches(key)) return true;
    for (const key of change.rows.keys()) if (this.inflight.touches(key)) return true;
    return false;
  }

  /** Whether a reconstruction failure against `entry` is a repeat worth reporting. */
  report(entry: ResultEntry): boolean {
    const seen = this.unresolved;
    if (seen !== undefined && seen.key === entry.key && seen.skeletonHash === entry.skeletonHash) {
      if (seen.reported) return false;
      seen.reported = true;
      return true;
    }
    this.unresolved = { key: entry.key, skeletonHash: entry.skeletonHash, reported: false };
    this.coveredMemo = undefined;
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
  private remoteScopeRefresh = 0;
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
    options: RunOptions = {},
  ): Stop {
    const { watchers } = this;
    const detached = Value.object(args);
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
      watcher = new Watcher(key, ref, detached, options, this.core.remoteEnabled, subscriber);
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
    if (source === "remote") this.forget();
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

  publish(refresh = false): Promise<void> {
    if (refresh) {
      this.remoteScopeRefresh += 1;
      this.forget();
    }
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
            if (served.cache) core.trace.change("cache", [...reads.tables]);
            if (watcher.last?.kind !== "value" || !Value.equal(watcher.last.value, served.value)) {
              watcher.last = { kind: "value", value: served.value };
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

  /** The hosted subscription a watcher scopes, or `undefined` when it has none; a failure is traced. */
  /** Drop every formed subscription, so the next publish re-reads the id map. */
  private forget(): void {
    for (const watcher of this.watchers.values()) watcher.described = undefined;
  }

  private async descriptor(watcher: Watcher, identity: string): Promise<Descriptor | undefined> {
    if (watcher.described?.identity === identity) return watcher.described.descriptor;
    const { core } = this;
    try {
      const resolved = core.registry.address(watcher.ref, core.scope);
      const watched = await core.registry.resolve(resolved.scope, resolved.name);
      const subscription =
        watched.placement === "local"
          ? undefined
          : await hostedPullArgs(core.store, watched.idPaths(watcher.args), watcher.args);
      const fn = functionName(watcher.ref);
      const descriptor =
        subscription === undefined
          ? undefined
          : {
              fn,
              ...subscription,
              resultCacheKey: await hashValue({
                functionPath: fn,
                argsKey: canonicalJson(subscription.args),
                identity,
                schemaHash: core.schema.hash ?? "local",
                moduleGraphHash: core.moduleGraphHash,
              }),
            };
      if (descriptor !== undefined || watched.placement === "local") {
        watcher.described = { identity, descriptor };
      }
      return descriptor;
    } catch (error) {
      this.remoteError(error);
      return undefined;
    }
  }

  private remoteError(error: unknown): void {
    const { trace } = this.core;
    trace.close(trace.open("remote.scope", {}), error);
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
    const refresh = this.remoteScopeRefresh;
    try {
      const scoped = [...this.watchers.values()].filter((watcher) => watcher.remoteScope());
      const identity = await this.identityKey();
      const resolved = await Promise.all(
        scoped.map((watcher) => this.descriptor(watcher, identity)),
      );
      if (version !== this.remoteScopeVersion) return;
      const unique = new Map<string, Descriptor>();
      for (const [index, subscription] of resolved.entries()) {
        if (subscription === undefined) continue;
        const described = scoped[index]?.described;
        const canonical = described?.canonical ?? canonicalJson(subscription);
        if (described !== undefined) described.canonical = canonical;
        unique.set(canonical, subscription);
      }
      const sorted = [...unique].sort(([left], [right]) =>
        left < right ? -1 : left > right ? 1 : 0,
      );
      const scope: RemoteScope = { subscriptions: sorted.map(([, subscription]) => subscription) };
      const key = sorted.map(([canonical]) => canonical).join("\n");
      if (key === this.remoteScopeKey && refresh === 0) return;
      const previousKey = this.remoteScopeKey;
      this.remoteScopeKey = key;
      await remote.scope.write(scope).catch((error) => {
        if (this.remoteScopeKey === key) this.remoteScopeKey = previousKey;
        this.remoteScopeRefresh += 1;
        this.remoteError(error);
      });
      if (this.remoteScopeRefresh === refresh) this.remoteScopeRefresh = 0;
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
    const key = (await this.descriptor(watcher, identity))?.resultCacheKey;
    const entry = key === undefined ? undefined : await store.result?.read(key);
    if (!entry) return { value, cache: false };
    const retained = new Retained(entry, store);
    const standing = await retained.stands(authority, visibleDocIds(value), core.mergeFields);
    watcher.coveredMemo = standing.covered ? entry.skeletonHash : undefined;
    if (!standing.retained) return { value, cache: false };
    try {
      const resolved = core.registry.address(watcher.ref, core.scope);
      const watched = await core.registry.resolve(resolved.scope, resolved.name);
      const reconstructed = await retained.reconstruct({
        tables: core.replicated,
        returns: watched.returnsJson,
      });
      watcher.unresolved = undefined;
      return { value: reconstructed, cache: true };
    } catch (error) {
      if (error instanceof UnattributableIdError) return { value, cache: false };
      if (!watcher.report(entry)) return { value, cache: false };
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
        const key = (await this.descriptor(watcher, identity))?.resultCacheKey;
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
  return JSON.stringify({ name, args: Value.json(args) });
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

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
