import { Value } from "./value";
import { randomId } from "../lib/random";
import { Signal } from "../lib/signal";
import { Change, type Commit, type CommitSource } from "./change";
import type { Core, Stop } from "./core";
import type { RunOptions } from "./runner";
import { Answers, type Decoded } from "./answers";
import type { Lease } from "./objects";
import type { CallRequest, CoreAnswer } from "../storage/call";
import type { FunctionReference } from "./functions";
import { functionName } from "./service";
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
  /** The answer this one follows, with the edits a subscriber holding it applies. */
  change?: Follows;
}

/** An answer's edits from the answer it follows, compared only when first read. */
export class Follows {
  #edits: WatchEdit[] | undefined;

  constructor(
    readonly from: unknown,
    private readonly next: unknown,
  ) {}

  get edits(): WatchEdit[] {
    return (this.#edits ??= Patch.edits(this.from, this.next));
  }
}
export type OnUpdateErrorCallback = (error: unknown) => void;
export type StopOnUpdate = Stop;

interface Subscriber {
  callback: OnUpdateCallback;
  onError: OnUpdateErrorCallback | undefined;
}

class Watcher {
  readonly subscribers: Set<Subscriber>;
  /** The name the core knows the watch by. */
  id = 0;
  last: { kind: "value"; value: unknown } | { kind: "error"; error: unknown } | undefined;
  /** Holds the file URLs the last answer names. */
  lease: Lease | undefined;
  /** The publications whose file URLs are still being swapped: only the latest is delivered. */
  publications = 0;
  /** Whether the core reads the deployment's copy for it, as last told. */
  hosted: boolean;

  readonly remoteScope: () => boolean;

  constructor(
    readonly key: string,
    options: RunOptions,
    hosted: boolean,
    subscriber: Subscriber,
  ) {
    this.remoteScope = options.remoteScope ?? (() => hosted);
    this.hosted = this.remoteScope();
    this.subscribers = new Set([subscriber]);
  }
}

/**
 * The watched queries of the host. The core keeps which commit reaches which watch, runs each,
 * decides what it answers (online from the deployment's copy of what it read, offline from the
 * store) and releases the answers in commit order; the host hands them to the subscribers. Every
 * change handed to `invalidate` is published on `changes` and reported to the core, which has
 * the watchers it reaches run again.
 */
export class Watch {
  /** Every change that reached the store, with its source; local mechanics, never public. */
  readonly changes = new Signal<Commit>({ change: new Change(), source: "local" });
  private readonly watchers = new Map<string, Watcher>();
  private readonly run = randomId("watch");
  /** The commit sequence the core last answered at. */
  private at = 0;

  constructor(
    private readonly core: Core,
    private readonly answers: Answers,
    private readonly request: (
      ref: FunctionReference,
      args: Record<string, unknown>,
      options: RunOptions,
    ) => CallRequest,
  ) {}

  open(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options: RunOptions = {},
  ): Stop {
    const { watchers } = this;
    const detached = Value.object(args, 1);
    const key =
      options.key ??
      watchKey(functionName(ref), { ...detached, __provider: options.provider ?? 0 });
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
      watcher = new Watcher(key, options, this.core.remoteEnabled, subscriber);
      const opened = watcher;
      watcher.id = this.core.store.watch.open(
        { publish: (at, answer) => this.publish(opened, at, answer) },
        options.provider ?? 0,
        this.request(ref, detached, options),
        watcher.hosted,
      );
      watchers.set(key, watcher);
    }
    return () => {
      watcher.subscribers.delete(subscriber);
      if (!watcher.subscribers.size) {
        watchers.delete(key);
        this.core.store.watch.close(watcher.id);
        watcher.lease?.release();
        watcher.lease = undefined;
      }
    };
  }

  /** Reports a change the host made to the store to the core, which runs the watches it reaches. */
  invalidate(change: Change, source: CommitSource = "local"): void {
    if (change.empty) return;
    this.changes.write({ change, source });
    if (this.watchers.size === 0) return;
    void this.core.store.watch.commit(change.wire()).then(
      (at) => {
        this.at = Math.max(this.at, at);
      },
      () => undefined,
    );
  }

  /**
   * The commit sequence now: a write that resolves after this has already been answered by every
   * watch it changed, and no answer read before it follows.
   */
  fresh(): Promise<Committed> {
    return Promise.resolve({ run: this.run, seq: this.at });
  }

  /**
   * Asks the watcher under `key`, or every watcher, whether the core reads the deployment's copy
   * for it, telling it each move.
   */
  rescope(key?: string): void {
    if (key === undefined) {
      for (const watcher of this.watchers.values()) this.scope(watcher);
      return;
    }
    const watcher = this.watchers.get(key);
    if (watcher) this.scope(watcher);
  }

  private scope(watcher: Watcher): void {
    const hosted = watcher.remoteScope();
    if (hosted === watcher.hosted) return;
    watcher.hosted = hosted;
    this.core.store.watch.scoped(watcher.id, hosted);
  }

  private live(watcher: Watcher): boolean {
    return this.watchers.get(watcher.key) === watcher;
  }

  /**
   * The core released the watcher's answer standing at the commit sequence `at`, after the commits
   * it must not overtake: `undefined` while it loads. An answer naming files reaches the
   * subscribers once their local URLs are minted; the promise answered ends when it has reached
   * them or a later one superseded it, and the settlements the core released behind it wait for it.
   */
  private publish(
    watcher: Watcher,
    at: number,
    answer: CoreAnswer | undefined,
  ): Promise<void> | undefined {
    if (!this.live(watcher)) return undefined;
    this.at = Math.max(this.at, at);
    const publication = ++watcher.publications;
    if (answer === undefined) {
      this.deliver(watcher, at, { kind: "loading" }, undefined);
      return undefined;
    }
    let decoded: Decoded;
    try {
      decoded = Answers.plain(answer);
    } catch (error) {
      this.deliver(watcher, at, { kind: "error", error }, undefined);
      return undefined;
    }
    const lease = this.core.objects.lease();
    if (decoded.files.size === 0) {
      this.deliver(watcher, at, { kind: "value", value: decoded.value }, lease);
      return undefined;
    }
    return this.answers.swapped(decoded.value, decoded.files, lease).then(
      (value) => {
        if (watcher.publications !== publication || !this.live(watcher)) lease.release();
        else this.deliver(watcher, at, { kind: "value", value }, lease);
      },
      (error: unknown) => {
        lease.release();
        if (watcher.publications === publication && this.live(watcher))
          this.deliver(watcher, at, { kind: "error", error }, undefined);
      },
    );
  }

  private deliver(
    watcher: Watcher,
    at: number,
    answer:
      | { kind: "value"; value: unknown }
      | { kind: "loading" }
      | { kind: "error"; error: unknown },
    lease: Lease | undefined,
  ): void {
    // The new answer's lease already holds what it names; the last one lets go after it.
    watcher.lease?.release();
    watcher.lease = lease;
    const info: WatchUpdateInfo = { at: { run: this.run, seq: at } };
    if (answer.kind === "error") {
      watcher.last = answer;
      for (const subscriber of watcher.subscribers) {
        if (subscriber.onError) callSafely(() => subscriber.onError?.(answer.error));
      }
      return;
    }
    if (answer.kind === "loading") {
      watcher.last = { kind: "value", value: undefined };
      for (const subscriber of watcher.subscribers)
        callSafely(() => subscriber.callback(undefined, info));
      return;
    }
    const last = watcher.last;
    const change = last?.kind === "value" ? new Follows(last.value, answer.value) : undefined;
    watcher.last = answer;
    for (const subscriber of watcher.subscribers) {
      callSafely(() =>
        subscriber.callback(answer.value, {
          ...info,
          ...(change === undefined ? {} : { change }),
        }),
      );
    }
  }
}

/** The key a watch of `name` over `args` is shared under, `__provider` among them. */
export function watchKey(name: string, args: Record<string, unknown>): string {
  return JSON.stringify({ name, args: Value.json(args) });
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
