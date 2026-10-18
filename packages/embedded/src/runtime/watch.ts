import type { UserIdentity } from "convex/server";
import { Value } from "./value";
import { randomId } from "../lib/random";
import { record } from "../lib/record";
import { Signal } from "../lib/signal";
import { canonicalJson, hashValue } from "../lib/hash";
import { Domain } from "../lib/domain";
import {
  decodeRefusal,
  EmbeddedError,
  errorMessage,
  fieldPending,
  hostedQueryError,
} from "../lib/error";
import type { RemoteQueryRefusal, RemoteSubscription, ResultEntry } from "../storage/types";
import { ReadAuthority, Retained, UnattributableIdError } from "./cache";
import { owner } from "./doc";
import { Answer } from "../lib/answer";
import { Cursor } from "../lib/cursor";
import { fieldValue } from "../schema/field";
import { connectionError, type EmbeddedReplicationConnectionState } from "./connection";
import { Change, type Commit, type CommitSource } from "./change";
import type { Core, Stop } from "./core";
import type { Queries, RunOptions } from "./execute";
import type { FunctionReference } from "./functions";
import { Readers } from "./readers";
import { Owed } from "./owed";
import { type Flight, Reads } from "./reads";
import { Scope } from "./scope";
import { functionName } from "./service";
import { hostedPullArgs } from "./subscription";
import { Patch, type WatchEdit } from "./patch";

export type OnUpdateCallback = (value: unknown, info?: WatchUpdateInfo) => void;
/**
 * A point in one runtime's commit sequence: `seq` counts the changes that reached its watchers,
 * and `run` names the runtime, since another runtime over the same store counts afresh.
 */
export interface Committed {
  run: string;
  seq: number;
}
export interface WatchUpdateInfo {
  /** Where the answer was read: it reflects every commit up to it. */
  at?: Committed;
  /** The edits from the answer this one follows, `from`, which a subscriber holding it applies. */
  change?: { from: unknown; edits: WatchEdit[] };
}
export type OnUpdateErrorCallback = (error: unknown) => void;
export type StopOnUpdate = Stop;

interface Subscriber {
  callback: OnUpdateCallback;
  onError: OnUpdateErrorCallback | undefined;
}

/**
 * What a run answers: its value, whether the deployment's copy answered it, and whether the answer
 * is complete: the deployment's copy of the page has reached the device, or no hosted copy exists.
 */
interface Served {
  value: unknown;
  cache: boolean;
  complete: boolean;
  /** Whether the run's own value answers whatever the hosted result holds. */
  local?: boolean;
}

interface Described {
  identity: string;
  descriptor: RemoteSubscription | undefined;
  canonical: string;
  /** The tables of the ids it mapped: a remote change to one of them may move it. */
  tables: ReadonlySet<string>;
  /**
   * Whether it names everything the watch pins. One whose pinned end's row has no hosted twin yet
   * is held without the end and formed again on every publish, since a push acknowledgement maps
   * that row without any change reaching the watchers.
   */
  whole: boolean;
}

class Watcher implements Flight {
  readonly subscribers: Set<Subscriber>;
  reads = new Reads();
  inflight: Reads | null = null;
  /** The commit sequence the run in flight reads at. */
  reading = 0;
  dirty = false;
  /** How many changes the watchers had been notified of when the run in flight began. */
  notified = 0;
  last: { kind: "value"; value: unknown } | { kind: "error"; error: unknown } | undefined;
  coveredMemo: string | undefined;
  /** The last answer is the run's own value, whatever the hosted result holds (`Served.local`). */
  local = false;
  /**
   * The hosted result the last run decoded, under the digest the store held it at: a run that
   * finds the store still holding that digest takes it again without decoding it.
   */
  retained: { key: string; digest: Uint8Array; entry: ResultEntry } | undefined;
  /** The last run read a collaborative field the device holds only as a manifest. */
  pending = false;
  unresolved?: { key: string; skeletonHash: string; reported: boolean };
  /**
   * The end each paginated read's first answer that was not done fixed, by read: Convex's query
   * journal. Every later run reads to it, so a row written into a page grows the page rather than
   * pushing its last row past the cursor the next page starts at.
   */
  ends = new Map<string, string>();
  /**
   * The hosted subscription last formed for this watcher under `identity`. A resolved one reads only
   * mapped ids, which only a remote change to their tables or a forced refresh can move, so a
   * local turn reuses it, and a remote change to other tables does too; one still waiting on an
   * unmapped id is never kept, because a push acknowledgement maps it without any change reaching
   * the watchers. One that read no id at all names no table, so no remote change moves it.
   */
  described?: Described;
  /** The tables this watcher is filed under for remote changes that may move its subscription. */
  readonly filed = new Set<string>();

  readonly remoteScope: () => boolean;

  constructor(
    readonly key: string,
    readonly ref: FunctionReference,
    readonly args: Record<string, unknown>,
    readonly options: RunOptions,
    hosted: boolean,
    subscriber: Subscriber,
    private readonly flying: Map<string, Set<Watcher>>,
  ) {
    this.remoteScope = options.remoteScope ?? (() => hosted);
    this.subscribers = new Set([subscriber]);
  }

  // A rerun in flight has an incomplete read set, so it is filed under each table it touches, and
  // any change to one counts as a hit.
  touch(reads: Reads, key: string): void {
    if (this.inflight !== reads) return;
    let flying = this.flying.get(key);
    if (flying === undefined) this.flying.set(key, (flying = new Set()));
    flying.add(this);
  }

  /** The run in flight ended: it leaves every table it touched. */
  land(): void {
    const reads = this.inflight;
    if (reads === null) return;
    this.inflight = null;
    for (const key of reads.tables) {
      const flying = this.flying.get(key);
      flying?.delete(this);
      if (flying?.size === 0) this.flying.delete(key);
    }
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
  private readonly readers = new Readers<Watcher>();
  /** Watchers with a rerun in flight, whose read set is still incomplete, by the tables it touched. */
  private readonly flying = new Map<string, Set<Watcher>>();
  /** Watchers whose `remoteScope` held when last asked; a forced refresh asks every watcher again. */
  private readonly scoped = new Set<Watcher>();
  /** Scoped watchers with no subscription kept, formed again on every publish. */
  private readonly pending = new Set<Watcher>();
  /** The watchers whose kept subscription a remote change may move, by the tables it can. */
  private readonly moving = new Map<string, Set<Watcher>>();
  /**
   * Watchers whose last run failed before it read anything: no write can change what they read,
   * so they run again on what can heal them, connecting or a new identity's scope.
   */
  private readonly healing = new Set<Watcher>();
  private readonly scope = new Scope<Watcher>();
  /**
   * Where each watched page pinned its end, by `Answer.pin`: the start of every page chained
   * from that page's provisional end.
   */
  private readonly starts = new Map<string, string>();
  /** The watchers with a page started at each page's pinned end, by `Answer.pin`. */
  private readonly anchored = new Map<string, Set<Watcher>>();
  /** Each refused hosted result's refusal, which every watcher answering into it reports. */
  private readonly refusals = new Map<string, RemoteQueryRefusal>();
  private scopeIdentity: string | undefined;
  /** How many changes the watchers have been notified of. */
  private notified = 0;
  private remoteScopeWritten = false;
  private remoteScopeRefresh = 0;
  private remoteScopeVersion = 0;
  private remoteScopePublish: Promise<void> | null = null;
  private remoteScopeQueued = false;
  /** How many changes have reached the watchers: the commit sequence an answer is read at. */
  private sequence = 0;
  private readonly run = randomId("watch");
  /**
   * Each watcher a change hit that has not answered since, with the sequence of the first change
   * it owes an answer for: a watcher answers, or finds its value unchanged, at or after it.
   */
  private readonly owed = new Owed<Watcher>();
  /**
   * Each `fresh` caller, waiting for every watcher a change up to its sequence hit to answer, in
   * sequence order from `answering` on.
   */
  private waiting: Array<{ seq: number; resolve: (at: Committed) => void }> = [];
  private answering = 0;
  /**
   * Whether the device is connected to its deployment, or still starting to be; see `shown`. A
   * device that replicates is, until its host reports otherwise (`connect`).
   */
  private connected: boolean;
  /**
   * Whether the store stands in the partition of the identity a watcher runs as. A watcher made as
   * another identity neither runs nor answers until it does, and `admit` runs every watcher again
   * when the partition moves.
   */
  private serves: (auth: UserIdentity | null | undefined) => boolean = () => false;
  /** Counts `admit`s: a run that spans one read across a partition move and answers nothing. */
  private admissions = 0;

  constructor(
    private readonly core: Core,
    private readonly query: Queries,
  ) {
    this.connected = core.remoteEnabled;
  }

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
    const detached = Value.object(args, 1);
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
        this.core.remoteEnabled,
        subscriber,
        this.flying,
      );
      watchers.set(key, watcher);
      this.rerun(watcher);
    }
    return () => {
      watcher.subscribers.delete(subscriber);
      if (!watcher.subscribers.size) {
        watchers.delete(key);
        this.paid(watcher);
        this.readers.delete(watcher, watcher.reads);
        watcher.reads.lease?.release();
        this.anchor(watcher, watcher.reads, undefined);
        for (const read of watcher.ends.keys()) {
          const page = Answer.pin(read);
          if (!this.anchored.has(page)) this.starts.delete(page);
        }
        this.enroll(watcher, false);
        this.unfile(watcher);
        this.healing.delete(watcher);
        void this.deleteResult(watcher);
        void this.publish();
      }
    };
  }

  invalidate(change: Change, source: CommitSource = "local"): void {
    if (change.empty) return;
    if (source === "remote") {
      const moved = new Set<Watcher>();
      for (const table of [...change.tables, ...change.rows.keys()])
        for (const watcher of this.moving.get(table) ?? []) moved.add(watcher);
      for (const watcher of moved) this.keep(watcher, undefined);
    }
    this.sequence += 1;
    // Judged at the commit, before its write resolves: a run in flight that read what the commit
    // changed must never answer, however late the notification below runs.
    for (const watcher of this.landing(change)) {
      watcher.dirty = true;
      this.owe(watcher);
    }
    this.changes.write({ change, source });
    this.flush(change, this.sequence);
  }

  /**
   * Resolves with the commit sequence as it stands now, once every watcher a commit up to it hit
   * has answered at or after it: a write that resolves after this has already been answered by
   * every watch it changed, and no answer read before it follows.
   */
  /** Whether a changed row of `table` needs its after image to reach the watches (`Readers.stabs`). */
  stabs(table: string): boolean {
    return this.readers.stabs(table);
  }

  fresh(): Promise<Committed> {
    const seq = this.sequence;
    return new Promise((resolve) => {
      this.waiting.push({ seq, resolve });
      this.answered();
    });
  }

  private answered(): void {
    if (this.answering === this.waiting.length) return;
    const { oldest } = this.owed;
    for (let waiter = this.waiting[this.answering]; waiter !== undefined;) {
      if (oldest <= waiter.seq) break;
      this.answering += 1;
      waiter.resolve({ run: this.run, seq: waiter.seq });
      waiter = this.waiting[this.answering];
    }
    if (2 * this.answering < this.waiting.length) return;
    this.waiting = this.waiting.slice(this.answering);
    this.answering = 0;
  }

  /** The watchers with a run in flight that touched a table `change` reaches. */
  private landing(change: Change): Set<Watcher> {
    const hit = new Set<Watcher>();
    for (const key of [...change.tables, ...change.rows.keys()])
      for (const watcher of this.flying.get(key) ?? []) hit.add(watcher);
    return hit;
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

  /** Installs the partition judge and runs every watcher again under it. */
  admit(serves: (auth: UserIdentity | null | undefined) => boolean): void {
    this.serves = serves;
    this.admissions += 1;
    for (const watcher of this.watchers.values()) this.rerun(watcher);
  }

  private rerun(watcher: Watcher): void {
    const { core, query, watchers } = this;
    if (!watchers.has(watcher.key)) return;
    if (!this.serves(watcher.options.auth)) {
      this.paid(watcher);
      return;
    }
    if (watcher.inflight) {
      watcher.dirty = true;
      return;
    }
    void core.trace.span("watch.rerun", { watch: watcher.key }, async () => {
      let reads = new Reads();
      // Each evaluation's lease goes to the read set it installs; one never installed (abandoned
      // for a newer run, a closed watch or a moved identity) lets go of what it was handed.
      const abandon = (): void => {
        if (watcher.reads !== reads) reads.lease?.release();
      };
      try {
        do {
          abandon();
          if (!this.serves(watcher.options.auth)) {
            this.paid(watcher);
            return;
          }
          watcher.dirty = false;
          watcher.notified = this.notified;
          reads = new Reads(watcher, core.objects.lease());
          reads.ends = watcher.ends;
          reads.starts = this.starts;
          watcher.inflight = reads;
          watcher.reading = this.sequence;
          if (core.store.remote !== undefined && this.rescope(watcher)) {
            reads.authority = new ReadAuthority();
          }
          const admissions = this.admissions;
          try {
            const value = await query.run(watcher.ref, watcher.args, {
              ...watcher.options,
              tracker: reads,
              built: watcher.reads.disclosed,
            });
            if (!watchers.has(watcher.key)) return;
            if (admissions !== this.admissions) {
              watcher.dirty = true;
              continue;
            }
            watcher.pending = false;
            this.healing.delete(watcher);
            const descriptor = watcher.described?.descriptor;
            const refusal =
              descriptor === undefined ? undefined : this.refusals.get(descriptor.resultCacheKey);
            if (descriptor !== undefined && refusal !== undefined) {
              throw Watch.#refused(descriptor.fn, refusal);
            }
            const served = this.shown(watcher, await this.serve(watcher, value, reads));
            watcher.local = served.local === true;
            this.pin(watcher, reads, served);
            this.track(watcher, reads);
            void this.publish();
            if (served.cache) core.trace.change("cache", [...reads.tables]);
            // A commit made this run stale while it read: the run again answers in its place.
            if (watcher.dirty) continue;
            const last = watcher.last;
            const change =
              last?.kind === "value"
                ? { from: last.value, edits: Patch.edits(last.value, served.shown) }
                : undefined;
            if (change === undefined || change.edits.length > 0) {
              watcher.last = { kind: "value", value: served.shown };
              for (const subscriber of watcher.subscribers) {
                callSafely(() =>
                  subscriber.callback(served.shown, {
                    // No commit since the run began changed what it read, or it would not
                    // answer, so the answer stands at every commit so far.
                    at: { run: this.run, seq: this.sequence },
                    ...(change === undefined ? {} : { change }),
                  }),
                );
              }
            }
            this.paid(watcher);
          } finally {
            watcher.land();
            queueMicrotask(() => this.answered());
          }
        } while (watcher.dirty && watchers.has(watcher.key));
      } catch (error) {
        if (!watchers.has(watcher.key)) return;
        watcher.local = false;
        if (reads.tables.size === 0) this.healing.add(watcher);
        this.track(watcher, reads);
        // A field the device holds only as a manifest is loaded by this watch's own page, which
        // discloses it: while connected the watch loads until the field lands and its table's
        // change runs it again; offline nothing can load it, and the watch answers why.
        watcher.pending = fieldPending(error);
        if (watcher.pending && this.connected) this.load(watcher);
        else {
          watcher.last = { kind: "error", error };
          for (const subscriber of watcher.subscribers) {
            if (subscriber.onError) callSafely(() => subscriber.onError?.(error));
          }
        }
        if (!watcher.dirty) this.paid(watcher);
        // A change notified while it ran may have healed it, though it read nothing the change hit.
        if (watcher.dirty || watcher.notified < this.notified) this.rerun(watcher);
      } finally {
        abandon();
      }
    });
  }

  /** `watcher` loads: its page is published, and it answers `undefined` unless it already does. */
  private load(watcher: Watcher): void {
    void this.publish();
    if (watcher.last?.kind === "value" && watcher.last.value === undefined) return;
    watcher.last = { kind: "value", value: undefined };
    for (const subscriber of watcher.subscribers)
      callSafely(() =>
        subscriber.callback(undefined, { at: { run: this.run, seq: this.sequence } }),
      );
  }

  /** `watcher` owes an answer for the changes from `from` on. */
  private owe(watcher: Watcher, from = this.sequence): void {
    // A closed watcher's run in flight never answers, so it owes nothing.
    if (this.watchers.get(watcher.key) === watcher) this.owed.owe(watcher, from);
  }

  /** A watcher answered, or found nothing changed, at or after every change it owed. */
  private paid(watcher: Watcher): void {
    if (this.owed.pay(watcher)) queueMicrotask(() => this.answered());
  }

  private flush(change: Change, from: number): void {
    if (!this.watchers.size || change.empty) {
      this.answered();
      return;
    }
    this.notified += 1;
    void this.core.trace.span("watch.notify", {}, async () => {
      const hit = new Set<Watcher>();
      this.readers.reach(change, hit);
      // A run in flight is judged by what it has read so far, never by its last run's reads.
      for (const watcher of hit) if (watcher.inflight !== null) hit.delete(watcher);
      for (const watcher of this.landing(change)) hit.add(watcher);
      for (const watcher of hit) {
        this.owe(watcher, from);
        this.rerun(watcher);
      }
      this.answered();
    });
  }

  private track(watcher: Watcher, reads: Reads): void {
    this.readers.delete(watcher, watcher.reads);
    const live = this.watchers.get(watcher.key) === watcher;
    this.anchor(watcher, watcher.reads, live ? reads : undefined);
    // The new reads' lease already holds what they were handed; the old ones let go after it.
    if (watcher.reads !== reads) watcher.reads.lease?.release();
    if (!live) reads.lease?.release();
    watcher.reads = reads;
    if (live) this.readers.add(watcher, reads);
  }

  /** Moves `watcher` from the pages its `old` reads started at to those `next` starts at. */
  private anchor(watcher: Watcher, old: Reads, next: Reads | undefined): void {
    for (const page of old.anchors) {
      const held = this.anchored.get(page);
      held?.delete(watcher);
      if (held?.size === 0) this.anchored.delete(page);
    }
    for (const page of next?.anchors ?? []) {
      let held = this.anchored.get(page);
      if (held === undefined) {
        held = new Set();
        this.anchored.set(page, held);
      }
      held.add(watcher);
    }
  }

  /**
   * Publishes the ends `watcher` pinned since `before`, and re-anchors each page chained from one
   * that moved: it reads again from the new end and forms its hosted subscription there, in place.
   */
  private ended(watcher: Watcher, before: ReadonlyMap<string, string>): void {
    for (const read of new Set([...before.keys(), ...watcher.ends.keys()])) {
      const end = watcher.ends.get(read);
      if (end === before.get(read)) continue;
      const page = Answer.pin(read);
      if (end === undefined) this.starts.delete(page);
      else this.starts.set(page, end);
      for (const chained of this.anchored.get(page) ?? []) {
        if (this.watchers.get(chained.key) !== chained) continue;
        this.keep(chained, undefined);
        this.rerun(chained);
      }
    }
  }

  /** Asks whether `watcher` is remote-scoped now and enrolls it accordingly. */
  private rescope(watcher: Watcher): boolean {
    const scoped = watcher.remoteScope();
    this.enroll(watcher, scoped && this.watchers.get(watcher.key) === watcher);
    return scoped;
  }

  private enroll(watcher: Watcher, scoped: boolean): void {
    if (scoped === this.scoped.has(watcher)) return;
    if (scoped) {
      // A done answer pinned while no hosted copy existed said only what the device held; kept,
      // it would pin the hosted page at the end of the range and pull the whole table.
      const before = new Map(watcher.ends);
      for (const [key, end] of before) {
        if (Cursor.decode(end)?.end === false) continue;
        watcher.ends.delete(key);
      }
      if (watcher.ends.size !== before.size) {
        this.keep(watcher, undefined);
        this.ended(watcher, before);
      }
    }
    const kept = watcher.described;
    if (scoped) {
      this.scoped.add(watcher);
      if (kept === undefined) this.pending.add(watcher);
      else if (kept.descriptor !== undefined)
        this.scope.hold(watcher, kept.canonical, kept.descriptor);
      return;
    }
    this.scoped.delete(watcher);
    this.pending.delete(watcher);
    if (kept?.descriptor !== undefined)
      this.scope.release(watcher, kept.canonical, kept.descriptor);
  }

  /** Takes `watcher` out of every table it was filed under. */
  private unfile(watcher: Watcher): void {
    for (const table of watcher.filed) this.moving.get(table)?.delete(watcher);
  }

  /** Replaces the subscription kept for `watcher`, keeping the scope and its indexes in step. */
  private keep(watcher: Watcher, described: Described | undefined): void {
    const scoped = this.scoped.has(watcher);
    const old = watcher.described;
    if (scoped && old?.descriptor !== undefined)
      this.scope.release(watcher, old.canonical, old.descriptor);
    watcher.described = described;
    // A watcher's arguments and boundary name the same tables whatever their mappings, so it stays
    // filed under them until it closes; a table's set is kept once empty, one per table at most.
    if (described !== undefined && this.watchers.get(watcher.key) === watcher)
      for (const table of described.tables) {
        let watchers = this.moving.get(table);
        if (!watchers) {
          watchers = new Set();
          this.moving.set(table, watchers);
        }
        watchers.add(watcher);
        watcher.filed.add(table);
      }
    if (!scoped) return;
    if (described === undefined) {
      this.pending.add(watcher);
      return;
    }
    if (described.whole) this.pending.delete(watcher);
    else this.pending.add(watcher);
    if (described.descriptor !== undefined)
      this.scope.hold(watcher, described.canonical, described.descriptor);
  }

  /**
   * Forms the subscription of every scoped watcher that has none kept under `identity`: only the
   * pending ones, unless the identity moved, which moves every subscription.
   */
  private async settle(identity: string): Promise<void> {
    if (identity !== this.scopeIdentity) {
      this.scopeIdentity = identity;
      for (const watcher of this.scoped) this.keep(watcher, undefined);
    }
    await Promise.all([...this.pending].map((watcher) => this.descriptor(watcher, identity)));
  }

  private async identityKey(): Promise<string> {
    return (await this.core.store.identity.read()).identityKey;
  }

  /**
   * Asks every watcher its scope again and drops every formed subscription. A watcher it scopes
   * anew runs again: one that answered before the device had a remote read with no hosted copy,
   * and connected it would otherwise stay loading though its copy is already held.
   */
  private forget(): void {
    for (const watcher of this.watchers.values()) {
      const was = this.scoped.has(watcher);
      if (this.core.store.remote !== undefined) this.enroll(watcher, watcher.remoteScope());
      this.keep(watcher, undefined);
      if ((!was && this.scoped.has(watcher)) || this.healing.has(watcher)) this.rerun(watcher);
    }
  }

  /** The hosted subscription a watcher scopes, or `undefined` when it has none; a failure is traced. */
  private async descriptor(
    watcher: Watcher,
    identity: string,
  ): Promise<RemoteSubscription | undefined> {
    if (watcher.described?.identity === identity && watcher.described.whole)
      return watcher.described.descriptor;
    const { core } = this;
    try {
      const resolved = core.registry.address(watcher.ref, core.scope);
      const watched = await core.registry.resolve(resolved.scope, resolved.name);
      const idPaths = watched.idPaths(watcher.args);
      const formed =
        watched.placement === "local"
          ? undefined
          : await hostedPullArgs(core.store, idPaths, watcher.args, watcher.ends, this.starts);
      const subscription = formed?.subscription;
      const fn = functionName(watcher.ref);
      const descriptor =
        subscription === undefined
          ? undefined
          : {
              fn,
              ...subscription,
              resultCacheKey: hashValue(Domain.VALUE, {
                functionPath: fn,
                args: subscription.args,
                // A page past the first is sent with its cursor nulled in `args`; its start keeps
                // its result apart from every other page of the chain.
                start: subscription.cursor ?? null,
                identity,
                schemaHash: core.schema.hash ?? "local",
                moduleGraphHash: core.moduleGraphHash,
              }),
            };
      if (descriptor !== undefined || watched.placement === "local") {
        this.keep(watcher, {
          identity,
          descriptor,
          canonical: descriptor === undefined ? "" : canonicalJson(descriptor),
          whole:
            descriptor === undefined || watcher.ends.size === 0 || descriptor.end !== undefined,
          tables: formed?.tables ?? new Set(),
        });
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
    return !this.core.remoteEnabled && !this.remoteScopeWritten && this.scoped.size === 0;
  }

  private async publishOnce(): Promise<void> {
    const remote = this.core.store.remote;
    if (remote === undefined || this.remoteScopeIdle) return;
    const version = ++this.remoteScopeVersion;
    const refresh = this.remoteScopeRefresh;
    try {
      await this.settle(await this.identityKey());
      if (version !== this.remoteScopeVersion) return;
      if (!this.scope.moved && refresh === 0) return;
      const scope = this.scope.write(refresh > 0);
      this.remoteScopeWritten = true;
      // A write the actor may not have taken up is followed by the whole scope.
      await remote.scope.write(scope).catch((error) => {
        this.remoteScopeRefresh += 1;
        this.remoteError(error);
      });
      if (this.remoteScopeRefresh === refresh) this.remoteScopeRefresh = 0;
    } catch (error) {
      if (version !== this.remoteScopeVersion) return;
      this.remoteError(error);
    }
  }

  /**
   * What a watch shows of `served`: while the device is connected, a watch with a hosted
   * subscription answers only once the deployment's copy of what it reads has landed, loading
   * (`undefined`, as Convex's `useQuery`) until then, so no app renders or saves against an answer
   * the store holds only part of; while it is offline, it answers from the store, which is then the
   * device's whole truth. A query with no hosted subscription (local-only, or a page chained from a
   * page's provisional end before that page pins) has nothing to wait for, and the store answers
   * it.
   */
  private shown(watcher: Watcher, served: Served): Served & { shown: unknown } {
    const loading =
      this.connected && !served.complete && watcher.described?.descriptor !== undefined;
    return { ...served, shown: loading ? undefined : served.value };
  }

  /**
   * Moves the device between connected and offline by the replication state its host reports:
   * starting is connected, since no event has yet said the deployment is out of reach, and only
   * `offline`, `error` or `closed` leaves the store the device's whole truth. Every watch answers
   * again when it moves.
   */
  connect(replication: EmbeddedReplicationConnectionState): void {
    const connected = replication.status === "starting" || replication.status === "online";
    if (connected === this.connected) return;
    this.connected = connected;
    for (const watcher of this.watchers.values()) this.rerun(watcher);
  }

  private async serve(watcher: Watcher, value: unknown, reads: Reads): Promise<Served> {
    const { core } = this;
    const { store } = core;
    const { authority } = reads;
    // A hosted file the run read has not landed: online the watch waits for it, as for a page.
    if (reads.waiting) return { value, cache: false, complete: false };
    // A run that read with no hosted copy is complete only while the watcher still has none: one
    // scoped while it ran answers before the deployment's copy of its page reached the device.
    if (authority === undefined)
      return { value, cache: false, complete: !this.scoped.has(watcher) };
    if (watcher.coveredMemo !== undefined && !authority.foreign && authority.misses.size === 0) {
      return { value, cache: false, complete: true, local: true };
    }
    // Every read here is a crossing to the store's thread: the one no other waits on goes out
    // beside the rest.
    const ahead = this.ahead(reads);
    ahead.catch(() => undefined);
    const identity = await this.identityKey();
    const key = (await this.descriptor(watcher, identity))?.resultCacheKey;
    const entry = key === undefined ? undefined : await this.retained(watcher, key);
    if (!entry) {
      const local = key === undefined && watcher.described !== undefined;
      return { value, cache: false, complete: local };
    }
    // A field the run read that holds the device's own record ahead of the deployment is an
    // optimistic edit, as a changed plain field is: the device shows its own write.
    if (await ahead) return { value, cache: false, complete: true };
    const retained = new Retained(entry, store);
    const standing = await retained.stands(authority, visibleDocIds(value), core.mergeFields);
    watcher.coveredMemo = standing.covered ? entry.skeletonHash : undefined;
    if (!standing.retained) return { value, cache: false, complete: true };
    try {
      const resolved = core.registry.address(watcher.ref, core.scope);
      const watched = await core.registry.resolve(resolved.scope, resolved.name);
      const reconstructed = await retained.reconstruct({
        tables: core.replicated,
        returns: watched.walks.returns,
      });
      // A field the result names is held at another seq: the copy is read once it reaches it.
      if (reconstructed === undefined) return { value, cache: false, complete: false };
      watcher.unresolved = undefined;
      const ended = await this.end(reads, reconstructed.value);
      return ended === undefined
        ? { value, cache: false, complete: true }
        : { value: ended, cache: true, complete: true };
    } catch (error) {
      if (error instanceof UnattributableIdError) return { value, cache: false, complete: true };
      // The deployment's copy cannot be read back over what the store holds: the device's own
      // run is no stand-in for it, so a connected watch loads until a copy it can read lands.
      if (watcher.report(entry))
        core.trace.close(
          core.trace.open("cache.serve", {}),
          `EMBEDDED_DESYNC: ${errorMessage(error)}`,
        );
      return { value, cache: false, complete: false };
    }
  }

  /** Whether a collaborative field the run read holds a record the deployment has not placed back. */
  private async ahead(reads: Reads): Promise<boolean> {
    const places = [...reads.docs].flatMap(([table, ids]) => {
      const fields = reads.disclosed.get(table);
      if (fields === undefined) return [];
      return [...ids].flatMap((id) => [...fields].map((field) => ({ table, id, field })));
    });
    return places.length > 0 && (await this.core.store.field.ahead(places));
  }

  /**
   * The hosted result at `key`, decoded only when the store holds it at another digest than the
   * one the watcher last decoded it at: staleness is the store's own digest of what it holds.
   */
  private async retained(watcher: Watcher, key: string): Promise<ResultEntry | undefined> {
    const known = watcher.retained?.key === key ? watcher.retained : undefined;
    const since = await this.core.store.result.since(key, known?.digest);
    if (since === undefined) {
      watcher.retained = undefined;
      return undefined;
    }
    if (since.entry === undefined) return known?.entry ?? (await this.core.store.result.read(key));
    watcher.retained = { key, digest: since.digest, entry: since.entry };
    return since.entry;
  }

  /**
   * A served page with the device's cursor at its end, never the deployment's: its provisional
   * end once it is done (the end it pinned, once it has), or else the cursor just past its last
   * row, which a page chained from it resolves to the deployment's own cursor through that row.
   * `undefined`, so the device's own
   * run answers, when no row the device holds names that end, or when the watch pinned its read
   * at another end: a page may only answer to the end its next page starts at. The value of a run
   * that paginated nothing is served as it is; one that paginated and answers no page is not
   * served, since a deployment cursor may sit anywhere in it.
   */
  private async end(reads: Reads, value: unknown): Promise<unknown> {
    const [read, ...others] = reads.pages;
    if (read === undefined) return value;
    const fields = record(value);
    if (fields === undefined || typeof fields.continueCursor !== "string" || others.length > 0)
      return undefined;
    if (fields.isDone !== false) {
      if (!read.pinned)
        return { ...fields, continueCursor: Answer.provisional(read.scope, read.key) };
      return Cursor.decode(read.continueCursor)?.end === true
        ? { ...fields, continueCursor: read.continueCursor }
        : undefined;
    }
    const id = record(Array.isArray(fields.page) ? fields.page.at(-1) : undefined)?._id;
    const table = typeof id === "string" ? owner(id) : undefined;
    const last =
      table === undefined || typeof id !== "string"
        ? undefined
        : this.core.store.doc.read(table, [id], [])[0];
    if (last === undefined) return undefined;
    const cursor = Cursor.at(
      read.scope,
      read.fields.map((field) => ({ field, value: fieldValue(last, field) })),
    );
    if (!read.pinned) return { ...fields, continueCursor: cursor.encode() };
    const pinned = Cursor.decode(read.continueCursor);
    if (pinned === undefined || !cursor.same(pinned, "_creationTime")) return undefined;
    return { ...fields, continueCursor: read.continueCursor };
  }

  /**
   * Keeps the ends of the paginated reads the answered run made, as Convex's journal holds only
   * the latest run's, and pins each unpinned one at the end it answered: a page not done at its
   * cursor, and a done page at the end of the range once the answer is complete, as Convex pins
   * one. A done answer given before the deployment's copy of the page reached the device only
   * says what the device holds so far, so it pins nothing. A moved pin forms the watch's hosted
   * subscription again, so the deployment's page ends where the device's does.
   */
  private pin(watcher: Watcher, reads: Reads, served: Served): void {
    const answered = served.cache ? record(served.value) : undefined;
    const ends = new Map<string, string>();
    for (const read of reads.pages) {
      const pinned = watcher.ends.get(read.key);
      if (pinned !== undefined) ends.set(read.key, pinned);
      if (pinned !== undefined || read.pinned) continue;
      const { isDone, continueCursor } =
        answered !== undefined && typeof answered.continueCursor === "string"
          ? { isDone: answered.isDone !== false, continueCursor: answered.continueCursor }
          : read;
      if (!isDone || served.complete) ends.set(read.key, continueCursor);
    }
    const moved =
      ends.size !== watcher.ends.size ||
      [...ends].some(([key, end]) => watcher.ends.get(key) !== end);
    const before = watcher.ends;
    watcher.ends = ends;
    if (moved && watcher.described !== undefined) this.keep(watcher, undefined);
    if (moved) this.ended(watcher, before);
  }

  /**
   * The error the query `path` refused as `refused` throws: as the deployment typed it, an
   * application's `ConvexError` as Convex's client throws it, else a replication failure.
   */
  static #refused(this: void, path: string, refused: RemoteQueryRefusal): Error {
    const { message = "", code, refusal, data } = refused;
    const typed = decodeRefusal(code, message, refusal);
    if (typed !== undefined) return typed;
    if (data !== undefined) return hostedQueryError(path, message, data);
    const connection = connectionError(message, "EMBEDDED_REPLICATION");
    return new EmbeddedError(connection.code, connection.message);
  }

  /**
   * Reruns the remote-scoped watchers whose hosted result keys are in `keys`, and those whose
   * query a refusal began or ended for: a refused query answers its refusal on its own watchers
   * until it ends, and never moves the connection.
   */
  async rerunResults(keys: string[], refusals: readonly RemoteQueryRefusal[] = []): Promise<void> {
    for (const refusal of refusals) {
      if (refusal.message === undefined) this.refusals.delete(refusal.resultCacheKey);
      else this.refusals.set(refusal.resultCacheKey, refusal);
    }
    const refused = new Set(refusals.map((refusal) => refusal.resultCacheKey));
    if ((!keys.length && !refused.size) || !this.scoped.size) return;
    // A store that ended under the tick answers the reruns below with its end, each watch's own
    // error, so the end reaches every watch it reaches and none is left unhandled.
    await this.identityKey()
      .then(async (identity) => await this.settle(identity))
      .catch((error: unknown) => this.remoteError(error));
    for (const key of new Set([...keys, ...refused])) {
      for (const watcher of this.scope.holders(key)) {
        // A watcher answering its own run's value would answer it again: nothing it read moved.
        if (watcher.local && !refused.has(key)) continue;
        if (this.watchers.has(watcher.key)) this.rerun(watcher);
      }
    }
  }

  private async deleteResult(watcher: Watcher): Promise<void> {
    const { store } = this.core;
    if (store.remote === undefined || !watcher.remoteScope() || store.result === undefined) return;
    try {
      const identity = await this.identityKey();
      const key = (await this.descriptor(watcher, identity))?.resultCacheKey;
      if (key === undefined || this.watchers.has(watcher.key)) return;
      await this.settle(identity);
      if (this.scope.holders(key).size > 0) return;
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
