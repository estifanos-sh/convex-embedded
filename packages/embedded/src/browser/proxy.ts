import type { Runner, RunnerCall, RunnerPath } from "../runtime/runner";
import type { RunMutationOptions } from "../runtime/mutation";
import type { RunOptions } from "../runtime/execute";
import type { Committed, StopOnUpdate } from "../runtime/watch";
import { functionName } from "../runtime/service";
import { failed, type ConnectionFrame } from "../runtime/connection";
import type {
  ConvexEmbeddedRemoteOptions,
  EmbeddedAuthState,
  EmbeddedRunner,
} from "../runtime/client";
import type { FunctionReference } from "../runtime/functions";
import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvariantError,
  EmbeddedNotOpenError,
  IndeterminateMutationError,
} from "../lib/error";
import { Signal } from "../lib/signal";
import { randomId } from "../lib/random";
import type { FieldRef, MergeField, MergeFieldPort } from "../storage/types";
import type { MergeRead } from "../storage/call";
import { Trace } from "../runtime/trace";
import { storageOwnerLockName, workerName } from "./coordinator/protocol";
import { runtimeScope, type BundleIdentity } from "./identity";
import { Opfs } from "./opfs";
import { Patch } from "./patch";
import { Program } from "./program";
import {
  deserializeError,
  serializeError,
  type EmbeddedWorker,
  type RuntimeIdentity,
  type SerializedError,
  type WatchPatch,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";
import { record } from "../lib/record";
import { Value } from "../runtime/value";
import { browserStorageId, browserStoragePath } from "./storage";
import { getTimerTime } from "../lib/time";

export interface WorkerRunnerInit {
  bundle: BundleIdentity;
  initTimeoutMs?: number;
  remote?: ConvexEmbeddedRemoteOptions;
}

/** The Web Locks manager as the page requests its storage-owner lock: at once, or queued. */
export interface PageLockManager {
  request<T>(
    name: string,
    options: { ifAvailable: true } | { signal: AbortSignal },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T>;
}

type BrowserEvent = "freeze" | "offline" | "online" | "pagehide" | "pageshow" | "resume";

export interface BrowserGlobal {
  addEventListener?: (type: BrowserEvent, callback: () => void) => void;
  navigator?: { onLine?: boolean; locks?: PageLockManager };
  removeEventListener?: (type: BrowserEvent, callback: () => void) => void;
}

/**
 * One worker generation: the dedicated worker, the page's claim on its storage-owner lock, and
 * the init it answered. `claim` answers whether the page owned storage when it first asked; a
 * follower keeps `queued` requesting the lock and holds it, once it arrives, until `released`.
 * `posted` settles once the init is on its way, which is all an ownership grant waits for: a
 * follower's init answers only once some leader serves it, and that leader may be this page.
 */
interface Link {
  /** What ended the generation, once it is disposed. */
  ended?: Error;
  owner: boolean;
  readonly claim: PromiseWithResolvers<boolean>;
  readonly posted: PromiseWithResolvers<void>;
  readonly queued: AbortController;
  readonly released: PromiseWithResolvers<void>;
  ready: Promise<void>;
  readonly runnerId: string;
  readonly stop: () => void;
  readonly worker: EmbeddedWorker;
}

interface PendingRequest {
  accepted: boolean;
  onAccepted: ((this: void, mutationId: string) => void) | undefined;
  reject(error: unknown): void;
  /**
   * When an init without progress ends its worker, by {@link getTimerTime}: the hang guard of a
   * worker that never opens, which the one watchdog timer enforces. No other request has one: it
   * settles by its answer or by its worker's end.
   */
  deadline: number | undefined;
  link: Link;
  request: WorkerRequest;
  resolve(value: unknown): void;
  timeoutMs: number | undefined;
}

interface Subscriber {
  callback(value: unknown): void;
  onError(error: unknown): void;
}

/**
 * One query the page watches across its worker, however many of the page's subscribers ask for
 * it: each answer crosses once and is handed to every subscriber here.
 */
interface Watch {
  args: Record<string, unknown>;
  key: string;
  lastValue: unknown;
  /** Whether the watch has answered: its first answer stands whatever sequence it was read at. */
  answered?: boolean;
  /** The error the worker last answered, which a subscriber joining since hears. */
  failed?: { error: unknown };
  name: string;
  options: RunOptions;
  started: boolean;
  stopped: boolean;
  subscribers: Set<Subscriber>;
}

type Frame = WorkerRequest extends infer R
  ? R extends WorkerRequest
    ? Omit<R, "id" | "runnerId">
    : never
  : never;

const DEFAULT_INIT_TIMEOUT_MS = 15_000;
const CLOSE_TIMEOUT_MS = 1_000;
const OFFLINE_HINT_PROBE_MS = 5_000;
const OFFLINE_HINT_RELEASE_MS = 60_000;

const mutation = (request: WorkerRequest): boolean =>
  request.op === "call" && request.path === "mutation";

declare const Worker:
  | undefined
  | (new (url: URL, options: { name?: string; type: "module" }) => EmbeddedWorker);

/**
 * The page's runner over its worker generations: every method crosses as `invoke(path, args)`
 * under its own path. A generation is opened as storage owner or follower on the page's lock and
 * told when the lock arrives; it is terminated on page freeze and handoff and replaced on resume,
 * with the retained watches reattached. The worker's auth requests are answered from `auth`, and
 * the device's network hint is forwarded, damped, to the worker's remote.
 */
export class WorkerRunner implements EmbeddedRunner {
  state: "active" | "suspended" | "closed" = "active";
  readonly local = { configured: false };
  private link: Link | undefined;
  /** What ended the current generation, when it was not a suspension. */
  private error: Error | undefined;
  private uncertain: IndeterminateMutationError | undefined;
  private runtime: RuntimeIdentity | undefined;
  private nextId = 1;
  private nextWatchId = 1;
  private observed = false;
  private networkOnline: boolean | undefined;
  private memory = false;
  private readonly initTimeoutMs: number;
  private readonly pending = new Map<number, PendingRequest>();
  /**
   * One timer for every pending request's deadline, armed for the earliest: a request settles
   * without touching a timer, which a timer per request would cost on each call.
   */
  private watchdog: { at: number; timer: ReturnType<typeof setTimeout> } | undefined;
  private readonly watches = new Map<number, Watch>();
  /** The id of the watch each query is shared under, by name, arguments and auth. */
  private readonly shared = new Map<string, number>();
  /** The commit of the newest mutation resolved here: no later answer is read before it. */
  private written: Committed | undefined;
  private readonly listeners = new Map<BrowserEvent, () => void>();
  /** The worker started at construction, until the first generation takes it. */
  private started: EmbeddedWorker | undefined;
  /**
   * The artifact, compiled once this page first holds storage: a follower's page never uses one,
   * and no browser can hand a module to another tab. Resolves `undefined` once a compile failed.
   */
  private compiled: Promise<Program | undefined> | undefined;
  /**
   * An offline hint is damped: browsers report `offline` while a connection still works, so the
   * hint holds until the device reports online, a probe sees it online, or a release timer ends.
   */
  private damped:
    | { probe: ReturnType<typeof setInterval>; release: ReturnType<typeof setTimeout> }
    | undefined;

  constructor(
    private readonly init: WorkerRunnerInit,
    private readonly auth?: EmbeddedAuthState,
    private readonly global: BrowserGlobal = globalThis,
    // Spelled as `new Worker(new URL(...))` so a bundler serving this entry sees the worker.
    private readonly source: () => EmbeddedWorker = () => {
      if (typeof Worker === "undefined") {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "ConvexEmbeddedClient browser runtime requires Dedicated Worker support. This browser cannot run @estifanos-sh/convex-embedded/browser.",
        );
      }
      return new Worker(new URL("./browser-embedded.mjs", import.meta.url), {
        name: "convex-embedded",
        type: "module",
      });
    },
    // A page that holds storage compiles the artifact off its worker's thread and hands the
    // module over; `null` leaves the worker to compile it.
    private readonly compile: (() => Promise<Program>) | null = () => Program.open(),
  ) {
    // The worker starts with the client, so an open finds its script loaded; it touches no origin
    // storage. A worker that cannot start is reported by `open`.
    try {
      this.started = source();
    } catch {}
    this.initTimeoutMs = init.initTimeoutMs ?? DEFAULT_INIT_TIMEOUT_MS;
    const suspend = () => this.suspend();
    const resume = () => void this.resume();
    this.listeners.set("freeze", suspend);
    this.listeners.set("pagehide", suspend);
    this.listeners.set("pageshow", resume);
    this.listeners.set("resume", resume);
    if (init.remote !== undefined) {
      const release = () => {
        if (!this.damped) return;
        this.undamp();
        this.hint(true);
      };
      this.listeners.set("online", () => {
        this.undamp();
        this.hint(true);
      });
      this.listeners.set("offline", () => {
        if (this.damped) return;
        this.damped = {
          probe: setInterval(() => {
            if (global.navigator?.onLine !== false) release();
          }, OFFLINE_HINT_PROBE_MS),
          release: setTimeout(release, OFFLINE_HINT_RELEASE_MS),
        };
        this.hint(false);
      });
    }
  }

  /**
   * Opens the first generation, resolving once its init is answered. The storage id
   * is read only here, so a client that never opens touches no origin storage; a generation that
   * failed is replaced by the next `open`.
   */
  async open(): Promise<void> {
    this.ensureOpen();
    if (this.uncertain) throw this.uncertain;
    if (this.runtime === undefined) {
      for (const [type, listener] of this.listeners) this.global.addEventListener?.(type, listener);
      if (this.init.remote !== undefined && this.global.navigator?.onLine === false) {
        queueMicrotask(() => this.listeners.get("offline")?.());
      }
    }
    this.runtime = this.init.bundle.runtime(browserStorageId());
    this.error = undefined;
    new Opfs().persist();
    this.link = this.spawn();
    await this.link.ready;
  }

  /**
   * Deletes the store. A live worker asks its scope's leader, which closes the store, deletes it
   * and reopens it while every tab's worker waits for the new term. Without one (the open failed)
   * the page deletes the files itself, and the next `open` starts fresh.
   */
  async reset(): Promise<void> {
    const link = this.link;
    const live =
      link !== undefined &&
      link.ended === undefined &&
      this.error === undefined &&
      (await link.ready.then(
        () => true,
        () => false,
      ));
    if (live) {
      await this.request(link, { op: "reset" }, {});
      return;
    }
    await this.end();
    await new Opfs().delete(browserStoragePath(this.runtime?.storageId ?? browserStorageId()));
  }

  /**
   * One port call, answered by the leader's runner. The frame around the result crossed the
   * worker boundary typed by this build; the value inside is the port's own. It settles by its
   * answer or by its worker's end, however long it takes; a mutation the worker accepted settles
   * indeterminate when the worker ends, since the worker may have run it.
   */
  async invoke<P extends RunnerPath>(
    path: P,
    args: RunnerCall<P>["args"],
    onAccepted?: (this: void, mutationId: string) => void,
  ): Promise<RunnerCall<P>["result"]> {
    const link = this.current();
    await link.ready;
    const result = await this.request(link, { args, op: "call", path }, { onAccepted });
    return result as RunnerCall<P>["result"];
  }

  readonly identity: Runner["identity"] = {
    read: () => this.invoke("identity.read", []),
    write: (identityKey) => this.invoke("identity.write", [identityKey]),
  };

  readonly remote = {
    identity: { read: () => this.invoke("remote.identity.read", []) },
    network: {
      write: async (online: boolean): Promise<void> => {
        this.networkOnline = online;
        const link = this.link;
        if (!link || this.state !== "active") return;
        await link.ready;
        await this.send(link, { online, op: "network" });
      },
    },
    scope: { write: () => this.invoke("remote.scope.write", []) },
  };

  readonly merge: MergeFieldPort = {
    manifest: { read: (at) => this.invoke("merge.manifest.read", [at]) },
    wal: { fence: { write: () => this.invoke("merge.wal.fence.write", []) } },
    field: (at) => new WorkerMergeField(this, at),
  };

  route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ) {
    return this.invoke("route", [functionName(ref), args, kind]);
  }

  query(ref: FunctionReference, args: Record<string, unknown> = {}, options: RunOptions = {}) {
    return this.invoke("query", [functionName(ref), args, { auth: options.auth }]);
  }

  async mutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const name = functionName(ref);
    const generated = options.mutationId === undefined;
    return await this.invoke(
      "mutation",
      [
        name,
        args,
        {
          auth: options.auth,
          mutationIsFresh: generated,
          mutationId: options.mutationId ?? `${this.current().runnerId}:${this.nextId++}`,
          ...(options.pushCall === undefined ? {} : { pushCall: options.pushCall }),
        },
      ],
      options.onAccepted,
    );
  }

  action(ref: FunctionReference, args: Record<string, unknown> = {}, options: RunOptions = {}) {
    return this.invoke("action", [functionName(ref), args, { auth: options.auth }]);
  }

  upload(url: string, blob: Blob) {
    return this.invoke("upload", [url, blob]);
  }

  readonly schema: Runner["schema"] = { read: () => this.invoke("schema.read", []) };

  readonly rows: Runner["rows"] = {
    read: (table, cursor) => this.invoke("rows.read", [table, cursor]),
    write: (table, id, fields) => this.invoke("rows.write", [table, id, fields]),
    delete: (table, id) => this.invoke("rows.delete", [table, id]),
    clear: () => this.invoke("rows.clear", []),
  };

  /** One trace across worker generations; the worker forwards its spans while anyone listens. */
  readonly trace = new Trace("page", {
    observe: (observed) => {
      this.observed = observed;
      if (this.link) this.observe(this.link);
    },
  });

  readonly changes = this.trace.commits;

  readonly connection = new Signal<ConnectionFrame>({});

  get durable(): boolean {
    return !this.memory;
  }

  invalidate(): void {}

  rerun(): void {}

  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: (value: unknown) => void,
    onError: (error: unknown) => void = () => undefined,
    options: RunOptions = {},
  ): StopOnUpdate {
    this.ensureOpen();
    const name = functionName(ref);
    const key = JSON.stringify({
      args: Value.json(Value.object(args)),
      auth: options.auth ?? null,
      name,
    });
    const subscriber: Subscriber = { callback, onError };
    const sharedId = this.shared.get(key);
    let watchId = sharedId ?? 0;
    let watch = sharedId === undefined ? undefined : this.watches.get(sharedId);
    if (watch === undefined) {
      watchId = this.nextWatchId++;
      watch = {
        args,
        key,
        lastValue: undefined,
        name,
        options,
        started: false,
        stopped: false,
        subscribers: new Set([subscriber]),
      };
      this.watches.set(watchId, watch);
      this.shared.set(key, watchId);
      if (this.link && this.state === "active") this.startWatch(this.link, watchId, watch);
    } else {
      const joined = watch;
      joined.subscribers.add(subscriber);
      queueMicrotask(() => {
        if (!joined.subscribers.has(subscriber) || joined.stopped) return;
        if (joined.failed !== undefined) callSafely(() => onError(joined.failed?.error));
        else if (joined.answered === true) callSafely(() => callback(joined.lastValue));
      });
    }
    const held = watch;
    const id = watchId;
    return () => {
      if (!held.subscribers.delete(subscriber) || held.subscribers.size > 0) return;
      this.drop(id, held);
      if (this.link && held.started) this.closeWatch(this.link, id);
    };
  }

  suspend(): void {
    if (this.state !== "active") return;
    this.state = "suspended";
    for (const [watchId, watch] of this.watches) {
      if (this.link && watch.started) this.closeWatch(this.link, watchId);
      watch.started = false;
    }
    if (this.memory) return;
    this.terminate(
      new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient worker was suspended."),
    );
  }

  async resume(): Promise<void> {
    if (this.state !== "suspended") return;
    if (this.uncertain) return;
    this.state = "active";
    this.error = undefined;
    const link = this.memory && this.link ? this.link : this.spawn();
    this.link = link;
    for (const [watchId, watch] of this.watches) this.startWatch(link, watchId, watch);
    if (this.networkOnline !== undefined) {
      await this.remote.network.write(this.networkOnline).catch(() => undefined);
    }
  }

  async close(): Promise<void> {
    if (this.state === "closed") return;
    this.state = "closed";
    for (const [type, listener] of this.listeners)
      this.global.removeEventListener?.(type, listener);
    this.undamp();
    await this.end();
  }

  /** Ends the current generation: its watches, and the worker that holds the store. */
  private async end(): Promise<void> {
    for (const watch of this.watches.values()) watch.stopped = true;
    this.watches.clear();
    this.shared.clear();
    this.started?.terminate?.();
    this.started = undefined;
    const link = this.link;
    if (!link) return;
    let graceful = false;
    try {
      await this.request(link, { op: "close" }, { timeoutMs: CLOSE_TIMEOUT_MS });
      graceful = true;
    } catch {
    } finally {
      this.link = undefined;
      this.dispose(link, new EmbeddedClosedError(), { terminate: !graceful });
    }
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  /** Ends the current generation at once, without a closing handshake. */
  terminate(
    error: Error = new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "ConvexEmbeddedClient worker was terminated during page teardown.",
    ),
  ): void {
    const link = this.link;
    this.link = undefined;
    if (link) this.dispose(link, error, { terminate: true });
  }

  private spawn(): Link {
    const { runtime: identity } = this;
    if (identity === undefined)
      throw new EmbeddedNotOpenError("ConvexEmbeddedClient has not been opened.");
    const worker = this.started ?? this.source();
    this.started = undefined;
    const runnerId = randomId("runner");
    const onMessage = (event: { data: WorkerResponse }) => {
      if (this.link === link) this.receive(link, event.data);
    };
    const onError = (event: unknown) => {
      if (this.link !== link) return;
      const error = workerEventError(event);
      this.connection.write(failed(error));
      this.fail(link, error);
    };
    worker.addEventListener("message", onMessage);
    worker.addEventListener("error", onError);
    worker.addEventListener("messageerror", onError);
    const link: Link = {
      claim: Promise.withResolvers<boolean>(),
      owner: false,
      posted: Promise.withResolvers<void>(),
      queued: new AbortController(),
      ready: Promise.resolve(),
      released: Promise.withResolvers<void>(),
      runnerId,
      stop: () => {
        worker.removeEventListener("message", onMessage);
        worker.removeEventListener("error", onError);
        worker.removeEventListener("messageerror", onError);
      },
      worker,
    };
    worker.start?.();
    link.posted.promise.catch(() => undefined);
    const { init, auth } = this;
    link.ready = link.claim.promise.then(async (storageOwner) => {
      link.owner = storageOwner;
      const compiling = storageOwner ? this.program() : undefined;
      const answered = this.request(
        link,
        {
          identity,
          op: "init",
          remote: init.remote
            ? {
                authFetchToken: auth !== undefined,
                convexClientHeader: init.remote.convexClientHeader,
                moduleGraphHash: identity.moduleGraphHash,
                contractId: identity.contractId,
                schemaHash: identity.schemaHash,
                url: init.remote.url,
              }
            : undefined,
          storagePath: browserStoragePath(identity.storageId),
          storageOwner,
          ...(compiling === undefined ? {} : { compiling: true }),
        },
        { timeoutMs: this.initTimeoutMs },
      );
      link.posted.resolve();
      if (compiling !== undefined) void compiling.then((program) => this.hand(link, program));
      const localConfigured = await answered;
      this.local.configured = localConfigured === true;
      if (this.observed) this.observe(link);
      // The worker holds its own lock from before it answers init until it dies; a worker the
      // browser kills answers nothing, so its death reaches the page only through that lock.
      void this.global.navigator?.locks
        ?.request(
          workerName(runtimeScope(identity), runnerId),
          { signal: link.queued.signal },
          () => {
            if (this.link !== link || this.state === "closed") return;
            const error = new EmbeddedError(
              "EMBEDDED_RUNTIME",
              "ConvexEmbeddedClient worker died.",
            );
            this.connection.write(failed(error));
            this.fail(link, error);
          },
        )
        .catch(() => undefined);
    });
    link.ready.catch((error: unknown) => this.fail(link, asError(error)));
    this.claim(link, identity);
    return link;
  }

  /**
   * The page's claim on its storage-owner lock. The first answer opens the worker as owner or
   * follower; a follower keeps a request queued and holds the lock once it arrives, until the
   * generation is disposed.
   */
  private claim(link: Link, identity: RuntimeIdentity): void {
    const locks = this.global.navigator?.locks;
    if (!locks) {
      link.claim.reject(
        new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "ConvexEmbeddedClient browser runtime requires Web Locks support.",
        ),
      );
      return;
    }
    const name = storageOwnerLockName(identity);
    const hold = async (): Promise<void> => {
      if (link.ended) return;
      link.claim.resolve(true);
      try {
        await this.own(link);
      } catch (error) {
        if (this.link === link) {
          this.connection.write(failed(error));
          this.fail(link, asError(error));
        }
        return;
      }
      await link.released.promise;
    };
    void locks
      .request(name, { ifAvailable: true }, async (lock) => {
        if (lock !== null) return hold();
        link.claim.resolve(false);
      })
      .then(() => {
        if (link.ended || link.owner) return;
        return locks.request(name, { signal: link.queued.signal }, hold);
      })
      .catch((error: unknown) => {
        link.claim.reject(error);
        this.fail(link, asError(error));
      });
  }

  /** The artifact this page compiles once it holds storage, or `undefined` when it compiles none. */
  private program(): Promise<Program | undefined> | undefined {
    this.compiled ??= this.compile?.().catch(() => undefined);
    return this.compiled;
  }

  /** Posts the compiled module, or none when the compile failed; the worker answers nothing. */
  private hand(link: Link, program: Program | undefined): void {
    if (link.ended) return;
    link.worker.postMessage({
      id: this.nextId++,
      op: "program",
      runnerId: link.runnerId,
      ...(program === undefined
        ? {}
        : {
            program: {
              metadata: program.metadata,
              module: program.module,
              streamed: program.streamed,
            },
          }),
    });
  }

  /** Tells the worker once that this page now owns storage. */
  private async own(link: Link): Promise<void> {
    await link.posted.promise;
    if (link.owner) return;
    link.owner = true;
    const compiling = this.program();
    if (compiling === undefined) {
      await this.send(link, { op: "owner" });
      return;
    }
    const promoted = this.send(link, { compiling: true, op: "owner" });
    void compiling.then((program) => this.hand(link, program));
    await promoted;
  }

  private observe(link: Link): void {
    void link.ready
      .then(() => this.send(link, { op: "observe", spans: this.observed }))
      .catch(() => undefined);
  }

  private hint(online: boolean): void {
    void this.remote.network.write(online).catch(() => undefined);
  }

  private undamp(): void {
    if (!this.damped) return;
    clearInterval(this.damped.probe);
    clearTimeout(this.damped.release);
    this.damped = undefined;
  }

  private startWatch(link: Link, watchId: number, watch: Watch): void {
    watch.lastValue = undefined;
    watch.failed = undefined;
    watch.started = false;
    void link.ready
      .then(async () => {
        if (watch.stopped || this.link !== link) return;
        watch.started = true;
        await this.request(
          link,
          {
            args: watch.args,
            auth: watch.options.auth,
            name: watch.name,
            op: "watch.open",
            watchId,
          },
          {},
        );
        if (watch.stopped && this.link === link) this.closeWatch(link, watchId);
      })
      .catch((error: unknown) => {
        if (this.link !== link) return;
        this.drop(watchId, watch);
        this.fan(watch, (subscriber) => subscriber.onError(error));
      });
  }

  private closeWatch(link: Link, watchId: number): void {
    void link.ready
      .then(() => this.send(link, { op: "watch.close", watchId }))
      .catch(() => undefined);
  }

  private send(link: Link, frame: Frame): Promise<unknown> {
    return this.request(link, frame, {});
  }

  private request(
    link: Link,
    frame: Frame,
    options: {
      onAccepted?(this: void, mutationId: string): void;
      timeoutMs?: number;
    },
  ): Promise<unknown> {
    if (link.ended) return Promise.reject(link.ended);
    return new Promise((resolve, reject) => {
      const request: WorkerRequest = { ...frame, id: this.nextId++, runnerId: link.runnerId };
      const pending: PendingRequest = {
        accepted: false,
        deadline: undefined,
        link,
        onAccepted: options.onAccepted,
        reject,
        request,
        resolve,
        timeoutMs: options.timeoutMs,
      };
      this.pending.set(request.id, pending);
      if (options.timeoutMs !== undefined) this.expireAfter(pending, options.timeoutMs);
      try {
        link.worker.postMessage(request);
      } catch (error) {
        this.pending.delete(request.id);
        reject(error);
      }
    });
  }

  private expireAfter(pending: PendingRequest, delayMs: number): void {
    const deadline = getTimerTime() + delayMs;
    pending.deadline = deadline;
    if (this.watchdog !== undefined && this.watchdog.at <= deadline) return;
    if (this.watchdog !== undefined) clearTimeout(this.watchdog.timer);
    this.watchdog = { at: deadline, timer: setTimeout(() => this.sweep(), delayMs) };
  }

  /** Expires every request past its deadline, then arms the watchdog for the earliest left. */
  private sweep(): void {
    this.watchdog = undefined;
    const now = getTimerTime();
    let next: PendingRequest | undefined;
    for (const pending of this.pending.values()) {
      if (pending.deadline === undefined) continue;
      if (pending.deadline <= now) {
        pending.deadline = undefined;
        this.expire(pending);
      } else if (next === undefined || pending.deadline < (next.deadline ?? Infinity)) {
        next = pending;
      }
    }
    if (next?.deadline !== undefined && this.pending.has(next.request.id)) {
      this.expireAfter(next, next.deadline - now);
    }
  }

  /** An init that made no progress for its interval ends its worker: the one hang guard. */
  private expire(pending: PendingRequest): void {
    this.fail(
      pending.link,
      new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `ConvexEmbeddedClient worker request "init" timed out after ${pending.timeoutMs}ms without progress. Worker was terminated.`,
      ),
    );
  }

  private writeInitProgress(): void {
    for (const pending of this.pending.values()) {
      if (pending.request.op !== "init" || pending.timeoutMs === undefined) continue;
      this.expireAfter(pending, pending.timeoutMs);
    }
  }

  private current(): Link {
    this.ensureOpen();
    if (this.error) throw this.error;
    if (!this.link || this.state !== "active") {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient browser runtime is suspended.",
      );
    }
    return this.link;
  }

  private ensureOpen(): void {
    if (this.state === "closed") throw new EmbeddedClosedError();
  }

  /** The generation died: it is terminated, and every watch hears why. */
  private fail(link: Link, error: Error): void {
    if (this.link !== link) return;
    this.error = error;
    this.terminate(error);
    for (const watch of this.watches.values()) {
      if (watch.stopped) continue;
      this.fan(watch, (subscriber) => subscriber.onError(error));
    }
    this.watches.clear();
    this.shared.clear();
  }

  private dispose(link: Link, error: Error, options: { terminate: boolean }): void {
    link.ended = error;
    link.stop();
    link.claim.reject(error);
    link.posted.reject(error);
    link.queued.abort();
    link.released.resolve();
    if (options.terminate) {
      link.worker.close?.();
      link.worker.terminate?.();
    }
    for (const pending of this.pending.values()) {
      pending.reject(
        mutation(pending.request) && pending.accepted ? new IndeterminateMutationError() : error,
      );
    }
    this.pending.clear();
    if (this.watchdog !== undefined) clearTimeout(this.watchdog.timer);
    this.watchdog = undefined;
  }

  private receive(link: Link, message: WorkerResponse): void {
    switch (message.op) {
      case "result":
        if (message.at !== undefined) this.write(message.at);
        return this.settle(message.id, message.error, message.result);
      case "accepted":
        return this.accept(message.id, message.mutationId);
      case "watch.value":
        if (this.stale(message.watchId, message.at)) return;
        return this.deliver(message.watchId, message.value);
      case "watch.patch":
        if (this.stale(message.watchId, message.at)) return;
        return this.patch(message.watchId, message.patch);
      case "watch.error": {
        const watch = this.watches.get(message.watchId);
        if (watch === undefined || watch.stopped) return;
        const error = deserializeError(message.error);
        watch.failed = { error };
        this.fan(watch, (subscriber) => subscriber.onError(error));
        return;
      }
      case "span":
        return this.trace.publish(message.span);
      case "connection": {
        const local = message.frame.local;
        // A local `starting` frame is the worker's open progress: the init watchdog re-arms on it.
        if (local?.status === "starting") this.writeInitProgress();
        if (local?.status === "ready" && !local.durable) this.memory = true;
        this.connection.write(message.frame);
        const replication = message.frame.replication;
        if (
          replication?.status === "error" &&
          replication.error.code === "EMBEDDED_COMMIT_INDETERMINATE"
        ) {
          const error = new IndeterminateMutationError(replication.error.message);
          this.uncertain = error;
          this.connection.write(failed(error));
          this.fail(link, error);
        }
        return;
      }
      case "auth":
        return this.answerAuth(link, message);
      case "terminal":
        return this.fail(link, deserializeError(message.error));
    }
  }

  private settle(id: number, error: SerializedError | undefined, result: unknown): void {
    const pending = this.pending.get(id);
    if (!pending) return;
    this.pending.delete(id);
    if (error) pending.reject(deserializeError(error));
    else pending.resolve(result);
  }

  private accept(id: number, mutationId: string): void {
    const pending = this.pending.get(id);
    if (!pending || !mutation(pending.request) || pending.accepted) return;
    pending.accepted = true;
    pending.onAccepted?.(mutationId);
  }

  /**
   * Whether an answer was read before a write this page already saw resolve. The worker posts every
   * answer a write changed before that write's result, so one arriving after it is a broken
   * ordering: the watch fails rather than show what the write replaced.
   */
  private stale(watchId: number, at: Committed | undefined): boolean {
    const watch = this.watches.get(watchId);
    const written = this.written;
    if (!watch?.answered || at === undefined || written === undefined) return false;
    // Another runtime over the store counts its own sequence; its answers follow what it read.
    if (at.run !== written.run || at.seq >= written.seq) return false;
    if (!watch.stopped) {
      const error = new EmbeddedInvariantError(
        `A watch answer read at commit ${at.seq} arrived after a write committed at ${written.seq}.`,
      );
      this.fan(watch, (subscriber) => subscriber.onError(error));
    }
    return true;
  }

  private write(at: Committed): void {
    const written = this.written;
    if (written === undefined || written.run !== at.run || written.seq < at.seq) this.written = at;
  }

  private deliver(watchId: number, value: unknown): void {
    const watch = this.watches.get(watchId);
    if (!watch || watch.stopped) return;
    watch.answered = true;
    watch.failed = undefined;
    watch.lastValue = value;
    this.fan(watch, (subscriber) => subscriber.callback(value));
  }

  /** Takes a watch out of the page's watches and the query's share. */
  private drop(watchId: number, watch: Watch): void {
    watch.stopped = true;
    this.watches.delete(watchId);
    if (this.shared.get(watch.key) === watchId) this.shared.delete(watch.key);
  }

  /** Hands an answer to each subscriber; one that throws keeps it from none of the others. */
  private fan(watch: Watch, call: (subscriber: Subscriber) => void): void {
    for (const subscriber of Array.from(watch.subscribers)) callSafely(() => call(subscriber));
  }

  private patch(watchId: number, patch: WatchPatch): void {
    const watch = this.watches.get(watchId);
    if (!watch || watch.stopped) return;
    try {
      const value = Patch.apply(watch.lastValue, patch);
      watch.answered = true;
      watch.failed = undefined;
      watch.lastValue = value;
      this.fan(watch, (subscriber) => subscriber.callback(value));
    } catch (error) {
      this.fan(watch, (subscriber) => subscriber.onError(error));
    }
  }

  /**
   * Answers a session's token request from the provider installed now, and refuses a session
   * bound to an earlier one: a session authenticates only as the identity it was started for, so
   * the writes its partition holds are never pushed under the next.
   */
  private answerAuth(link: Link, request: Extract<WorkerResponse, { op: "auth" }>): void {
    const { authRequestId, forceRefreshToken } = request;
    const answer = (frame: Frame) =>
      link.worker.postMessage({
        ...frame,
        id: this.nextId++,
        runnerId: link.runnerId,
      } satisfies WorkerRequest);
    const provider = this.auth?.provider ?? 0;
    const replaced = () => (this.auth?.provider ?? 0) !== provider;
    if (request.provider !== undefined && request.provider !== provider) {
      answer({ authRequestId, op: "auth", replaced: true });
      return;
    }
    void Promise.resolve()
      .then(async () => (await this.auth?.fetchToken?.({ forceRefreshToken })) ?? null)
      .then(
        (token) =>
          answer(
            replaced()
              ? { authRequestId, op: "auth", replaced: true }
              : { authRequestId, op: "auth", provider, token },
          ),
        (error) => answer({ authRequestId, error: serializeError(error), op: "auth" }),
      );
  }
}

/** One field's engine over the worker; the field travels first in every argument list. */
class WorkerMergeField implements MergeField {
  constructor(
    private readonly runner: WorkerRunner,
    private readonly at: FieldRef,
  ) {}

  has(): Promise<boolean> {
    return this.runner.invoke("merge.field.has", [this.at]);
  }

  read(requests: readonly MergeRead[]) {
    return this.runner.invoke("merge.field.read", [this.at, requests]);
  }
}

function asError(error: unknown): Error {
  return error instanceof Error ? error : new EmbeddedError("EMBEDDED_RUNTIME", String(error));
}

function workerEventError(event: unknown): Error {
  const value = record(event) ?? {};
  if (value.error instanceof Error) return value.error;
  const message = typeof value.message === "string" ? value.message : "";
  const location = workerEventLocation(value);
  if (message.length > 0) {
    return new EmbeddedError("EMBEDDED_RUNTIME", location ? `${message} (${location})` : message);
  }
  const type = typeof value.type === "string" && value.type.length > 0 ? value.type : "error";
  return new EmbeddedError(
    "EMBEDDED_RUNTIME",
    `ConvexEmbeddedClient worker failed: ${type}${location ? ` (${location})` : ""}.`,
  );
}

function workerEventLocation(value: Record<string, unknown>): string {
  if (typeof value.filename !== "string" || value.filename.length === 0) return "";
  const line = typeof value.lineno === "number" ? value.lineno : undefined;
  const column = typeof value.colno === "number" ? value.colno : undefined;
  if (line === undefined) return value.filename;
  return column === undefined ? `${value.filename}:${line}` : `${value.filename}:${line}:${column}`;
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
