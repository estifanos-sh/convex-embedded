import { failed } from "../client/connection";
import type { ConvexEmbeddedRemoteOptions } from "../client/client";
import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvariantError,
  StoreHeldError,
} from "../lib/error";
import { Signal } from "../lib/signal";
import { randomId } from "../lib/random";
import {
  channelName,
  clientName,
  storageOwnerLockName,
  workerName,
  type BroadcastChannelLike,
  type Message,
} from "./coordinator/protocol";
import { Peer } from "./coordinator/peer";
import { runtimeScope, type BundleIdentity } from "../worker/identity";
import type { Functions } from "../client/described";
import { Opfs } from "./opfs";
import { Program } from "./program";
import type { EmbeddedWorker, RuntimeIdentity, WorkerResponse } from "../worker/protocol";
import { asError, PortRunner, type Link as PortLink } from "../worker/port";
import { record } from "../lib/record";
import { browserStorageId, browserStoragePath } from "./storage";
import { Once } from "../lib/once";
import { Stage } from "./stage";
import type { Again, Written } from "../../../../docs/spec/storage/opfs.md";
import type { Leave, Receipt, Suspended } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Edges } from "../../../../docs/spec/storage/durability.md";

export interface WorkerRunnerInit {
  bundle: BundleIdentity;
  functions: Functions;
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

type BrowserEvent =
  | "focus"
  | "freeze"
  | "beforeunload"
  | "keydown"
  | "offline"
  | "online"
  | "pagehide"
  | "pageshow"
  | "pointerdown"
  | "resume"
  | "visibilitychange";

interface Listening {
  readonly capture: boolean;
}

export interface BrowserGlobal {
  BroadcastChannel?: new (name: string) => BroadcastChannelLike;
  addEventListener?: (type: BrowserEvent, callback: () => void, options: Listening) => void;
  document?: { visibilityState?: string };
  navigator?: { onLine?: boolean; locks?: PageLockManager };
  removeEventListener?: (type: BrowserEvent, callback: () => void, options: Listening) => void;
}

/**
 * One worker generation: the dedicated worker, the page's claim on its storage-owner lock, and
 * the init it answered. `claim` answers whether the page owned storage when it first asked; a
 * follower keeps `queued` requesting the lock and holds it, once it arrives, until `released`.
 * `posted` settles once the init is on its way, which is all an ownership grant waits for: a
 * follower's init answers only once some leader serves it, and that leader may be this page.
 */
interface Link extends PortLink {
  owner: boolean;
  /** The worker was told the page is leaving, and ends itself once its store's files closed. */
  departed: boolean;
  readonly claim: PromiseWithResolvers<boolean>;
  readonly posted: PromiseWithResolvers<void>;
  readonly queued: AbortController;
  readonly released: PromiseWithResolvers<void>;
  /** The worker's own lock, which it holds from its `leased` frame until it dies. */
  readonly lock: string;
  readonly stop: () => void;
  readonly worker: EmbeddedWorker;
}

declare const Worker:
  | undefined
  | (new (url: URL, options: { name?: string; type: "module" }) => EmbeddedWorker);

/**
 * The page's runner over its worker generations: every method crosses as `invoke(path, args)`
 * under its own path. A generation is opened as storage owner or follower on the page's lock and
 * told when the lock arrives; it is terminated on page freeze and handoff and replaced on resume,
 * with the retained watches reattached. The worker's auth requests are answered from `auth`, and
 * on each `online` and `offline` event what `navigator.onLine` reads is forwarded to the worker's
 * remote: the state, not the event's name, since Chromium fires `online` at a document it is
 * navigating away from while its emulated network stays down, which the worker would dial on. A
 * generation whose store files an ended worker still held wakes its client as {@link Again} says.
 * A page that turns hidden fences the store ({@link Edges}).
 */
export class WorkerRunner extends PortRunner<Link> {
  readonly woken = new Signal<void>(undefined);
  private runtime: RuntimeIdentity | undefined;
  private networkOnline: boolean | undefined;
  private readonly closing = new Once();
  /** Every runner id this page's workers took: a session's page is named by one of them. */
  private readonly mine = new Set<string>();
  /** The runner whose page's provider holds the session of the term this page last heard from. */
  private owner: string | undefined;
  private readonly listeners = new Map<BrowserEvent, () => void>();
  /** The worker started at construction, until the first generation takes it. */
  private started: EmbeddedWorker | undefined;
  /**
   * The artifact, compiled once this page first holds storage: a follower's page never uses one,
   * and no browser can hand a module to another tab. Resolves `undefined` once a compile failed.
   */
  private compiled: Promise<Program | undefined> | undefined;
  private readonly global: BrowserGlobal = globalThis;
  /** {@link Receipt} */
  private holding: Promise<void> | undefined;
  private readonly leaving = new AbortController();
  private readonly left = Promise.withResolvers<void>();
  private generation = 0;
  private hearing: readonly Peer[] = [];
  /** {@link Stranded} */
  private staging: Stage | undefined;
  /** The ended clients this page carries, or waits on the lock of to carry. */
  private readonly carrying = new Set<string>();

  constructor(private readonly init: WorkerRunnerInit) {
    super();
    // The worker starts with the client, so an open finds its script loaded; it touches no origin
    // storage. A worker that cannot start is reported by `open`.
    try {
      this.started = WorkerRunner.source();
    } catch {}
    const suspend = () => this.suspend();
    const resume = () => {
      void this.resume();
      this.wake();
    };
    const wake = () => this.wake();
    this.listeners.set("beforeunload", suspend);
    this.listeners.set("freeze", suspend);
    this.listeners.set("pagehide", suspend);
    this.listeners.set("pageshow", resume);
    this.listeners.set("resume", resume);
    this.listeners.set("focus", wake);
    this.listeners.set("keydown", wake);
    this.listeners.set("pointerdown", wake);
    this.listeners.set("visibilitychange", () => {
      if (this.global.document?.visibilityState !== "hidden") this.wake();
      else if (this.state === "active" && this.link !== undefined)
        this.flush().catch(() => undefined);
    });
    const network = () => this.hint(this.global.navigator?.onLine !== false);
    this.listeners.set("online", () => {
      if (init.remote !== undefined) network();
      this.wake();
    });
    if (init.remote !== undefined) this.listeners.set("offline", network);
  }

  hosted(name: string): boolean {
    return this.init.functions.hosted(name);
  }

  private get stages(): Stage | undefined {
    this.staging ??= Stage.open(
      runtimeScope(this.runtime ?? this.init.bundle.runtime(browserStorageId())),
    );
    return this.staging;
  }

  protected override stage(
    mutationId: string,
    path: string,
    args: Record<string, unknown>,
    landed: number | undefined,
  ): void {
    this.stages?.write({ mutationId, path, args, ...(landed === undefined ? {} : { landed }) });
  }

  protected override unstage(mutationId: string): void {
    this.stages?.remove(mutationId);
  }

  /** Every other client whose frames the stage holds is carried once its page ends. */
  protected override attached(): void {
    for (const client of this.stages?.clients() ?? [])
      if (client !== this.client) this.take(client, false);
  }

  protected override attend(client: string): void {
    this.take(client, true);
  }

  /**
   * Takes `client`'s lock, granted once its page ended, and in the grant's task reads its frames
   * and carries them; once each settled, the lock goes and the leader hears the client ended.
   */
  private take(client: string, told: boolean): void {
    const { runtime } = this;
    const locks = this.global.navigator?.locks;
    if (runtime === undefined || locks === undefined) return;
    if (this.carrying.has(client) && !told) return;
    this.carrying.add(client);
    void locks
      .request(clientName(runtimeScope(runtime), client), { signal: this.leaving.signal }, () => {
        const carried = (this.stages?.read(client) ?? []).map((staged) =>
          this.carry(client, staged.mutationId, staged.path, staged.args, staged.landed).catch(
            () => undefined,
          ),
        );
        return Promise.all(carried).then(() => {
          this.carrying.delete(client);
          this.link?.port.postMessage({ client, id: this.nextId++, op: "lost" });
        });
      })
      .catch(() => undefined);
  }

  /**
   * Opens the first generation, resolving once its init is answered. The storage id
   * is read only here, so a client that never opens touches no origin storage; a generation that
   * failed is replaced by the next `open`.
   */
  async open(): Promise<void> {
    this.ensureOpen();
    if (this.runtime === undefined) {
      for (const [type, listener] of this.listeners)
        this.global.addEventListener?.(type, listener, WorkerRunner.listening(type));
      if (this.init.remote !== undefined && this.global.navigator?.onLine === false) {
        queueMicrotask(() => this.listeners.get("offline")?.());
      }
    }
    this.error = undefined;
    this.ending = false;
    let link: Link;
    try {
      this.runtime = this.init.bundle.runtime(browserStorageId());
      new Opfs().persist();
      link = this.spawn();
    } catch (error) {
      this.abandon(asError(error));
      throw error;
    }
    this.link = link;
    await link.ready;
  }

  /**
   * Deletes the store. A live worker asks its scope's leader, which closes the store, deletes it
   * and reopens it while every tab's worker waits for the new term. Without one (the open failed)
   * the page deletes the files itself, and the next `open` starts fresh.
   */
  reset(): Promise<void> {
    const link = this.link;
    if (
      link !== undefined &&
      link.ended === undefined &&
      this.error === undefined &&
      this.state === "active"
    )
      return this.request(link, { op: "reset" }, true).then(() => undefined);
    return this.erase(this.nextId);
  }

  private async erase(before: number): Promise<void> {
    await this.end();
    this.abandon(new EmbeddedClosedError(), before);
    await new Opfs().delete(browserStoragePath(this.runtime?.storageId ?? browserStorageId()));
  }

  get held(): boolean {
    return this.state === "active" && StoreHeldError.decode(this.error) !== undefined;
  }

  private wake(): void {
    if (this.state === "suspended") void this.resume();
    else if (this.held) this.woken.write(undefined);
  }

  /** {@link Again} */
  private hear(): void {
    const { runtime } = this;
    const Channel = this.global.BroadcastChannel;
    if (runtime === undefined || Channel === undefined || this.hearing.length > 0) return;
    const scope = runtimeScope(runtime);
    const seeker = randomId("runner");
    const listen = {
      foreign: () => undefined,
      message: (message: Message) => {
        if (message.op === "lead") this.wake();
      },
    };
    const control = new Peer(new Channel(channelName(scope, "control")), listen);
    this.hearing = [control, new Peer(new Channel(channelName(scope, `worker:${seeker}`)), listen)];
    control.send({ op: "seek", workerId: seeker });
  }

  private unhear(): void {
    for (const peer of this.hearing) peer.close();
    this.hearing = [];
  }

  /**
   * Tells the worker's remote the device's network hint, now and after every resume.
   * See {@link Written}.
   */
  private async network(online: boolean): Promise<void> {
    this.networkOnline = online;
    const link = this.link;
    if (!link || this.state !== "active") return;
    await link.ready;
    await this.send(link, { online, op: "network" });
  }

  suspend(): void {
    if (this.state !== "active") return;
    this.state = "suspended";
    for (const watch of this.watches.values()) watch.started = false;
    // A frozen page's tasks may never run again, so nothing is awaited here: the worker is told to
    // leave rather than terminated, so it fences and closes the store's files before its store
    // lock goes (`depart`).
    const link = this.link;
    if (link !== undefined) {
      link.departed = true;
      link.worker.postMessage({ id: this.nextId++, op: "depart" });
    }
    this.terminate(
      new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient worker was suspended."),
    );
  }

  async resume(): Promise<void> {
    if (this.state !== "suspended") return;
    this.state = "active";
    this.error = undefined;
    const link = this.spawn();
    this.link = link;
    for (const [watchId, watch] of this.watches) this.startWatch(link, watchId, watch);
    if (this.networkOnline !== undefined) {
      await this.network(this.networkOnline).catch(() => undefined);
    }
  }

  /** Idempotent: every call answers what the one close did. */
  close(): Promise<void> {
    return this.closing.run(() => {
      this.state = "closed";
      this.unhear();
      for (const [type, listener] of this.listeners)
        this.global.removeEventListener?.(type, listener, WorkerRunner.listening(type));
      return this.end().finally(() => {
        this.abandon(new EmbeddedClosedError());
        this.leaving.abort();
        this.left.resolve();
      });
    });
  }

  /**
   * Ends the current generation: its watches, and the worker that holds the store. It waits for
   * the worker's close answer, which comes once the leader's store has run its shutdown
   * checkpoint, or for the worker's end (its `error` or `messageerror`, a terminal frame, or its
   * lock released by its death), and rejects with the failure either one names.
   */
  private async end(): Promise<void> {
    for (const watch of this.watches.values()) watch.stopped = true;
    this.watches.clear();
    this.started?.terminate?.();
    this.started = undefined;
    const link = this.link;
    if (!link) return;
    // The worker learns its runtime from the init frame, which the close must follow.
    const posted = await link.posted.promise.then(
      () => true,
      () => false,
    );
    if (!posted) return;
    try {
      await this.request(link, { op: "close" });
    } catch (error) {
      if (this.link === link) {
        this.link = undefined;
        this.dispose(link, asError(error));
      }
      throw error;
    }
    if (this.link !== link) return;
    this.link = undefined;
    this.dispose(link, new EmbeddedClosedError());
  }

  private spawn(): Link {
    this.unhear();
    const { runtime: identity } = this;
    if (identity === undefined)
      throw new EmbeddedInvariantError("ConvexEmbeddedClient has not been opened.");
    const worker = this.started ?? WorkerRunner.source();
    this.started = undefined;
    const runnerId = randomId("runner");
    const lock = workerName(runtimeScope(identity), runnerId);
    const held = this.owner !== undefined && this.mine.has(this.owner);
    this.mine.add(runnerId);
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
      departed: false,
      lock,
      owner: false,
      port: worker,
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
    this.adopt(link);
    link.posted.promise.catch(() => undefined);
    const { init } = this;
    const generation = ++this.generation;
    link.ready = Promise.all([link.claim.promise, this.hold(identity)]).then(
      async ([storageOwner]) => {
        link.owner = storageOwner;
        const compiling = storageOwner ? this.program() : undefined;
        const answered = this.request(link, {
          carried: this.handed(link, held),
          client: this.client,
          generation,
          identity,
          op: "init",
          runnerId: link.runnerId,
          remote: init.remote
            ? {
                convexClientHeader: init.remote.convexClientHeader,
                moduleGraphHash: identity.moduleGraphHash,
                contractId: identity.contractId,
                schemaHash: identity.schemaHash,
                url: init.remote.url,
                ...(this.networkOnline === false ? { offline: true } : {}),
              }
            : undefined,
          storagePath: browserStoragePath(identity.storageId),
          storageOwner,
          ...(compiling === undefined ? {} : { compiling: true }),
        });
        this.sent(link);
        link.posted.resolve();
        if (compiling !== undefined) void compiling.then((program) => this.hand(link, program));
        const localConfigured = await answered;
        this.local.configured = localConfigured === true;
        if (this.observed) this.observe(link);
      },
    );
    link.ready.catch((error: unknown) => this.fail(link, asError(error)));
    this.claim(link, identity);
    return link;
  }

  /**
   * The page's lock on its client, granted before its first worker opens and held until it closes,
   * so a leader that attends it finds the page holding it ({@link Receipt}).
   */
  private hold(identity: RuntimeIdentity): Promise<void> {
    this.holding ??= new Promise<void>((resolve, reject) => {
      const locks = this.global.navigator?.locks;
      if (!locks) return resolve();
      void locks
        .request(
          clientName(runtimeScope(identity), this.client),
          { signal: this.leaving.signal },
          () => {
            resolve();
            return this.left.promise;
          },
        )
        .catch(reject);
    });
    return this.holding;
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

  /**
   * The artifact this page compiles once it holds storage, off its worker's thread, to hand the
   * module over; `undefined` when the compile failed.
   */
  private program(): Promise<Program | undefined> {
    this.compiled ??= Program.open().catch(() => undefined);
    return this.compiled;
  }

  // Spelled as `new Worker(new URL(...))` so a bundler serving this entry sees the worker.
  /** {@link Leave} */
  private static listening(type: BrowserEvent): Listening {
    return { capture: type === "freeze" || type === "resume" };
  }

  private static source(): EmbeddedWorker {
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
  }

  /** Posts the compiled module, or none when the compile failed; the worker answers nothing. */
  private hand(link: Link, program: Program | undefined): void {
    if (link.ended) return;
    link.worker.postMessage({
      id: this.nextId++,
      op: "program",
      ...(program === undefined
        ? {}
        : {
            program: {
              icu: program.icu,
              module: program.module,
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

  /**
   * Watches the worker's own lock, which it holds from its `leased` frame until it dies: a worker
   * the browser kills answers nothing, so its death reaches the page only through that lock.
   */
  protected override leased(link: Link): void {
    void this.global.navigator?.locks
      ?.request(link.lock, { signal: link.queued.signal }, () => {
        if (this.link !== link) return;
        const error = new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient worker died.");
        this.connection.write(failed(error));
        this.fail(link, error);
      })
      .catch(() => undefined);
  }

  private hint(online: boolean): void {
    void this.network(online).catch(() => undefined);
  }

  protected release(link: Link, error: Error): void {
    link.stop();
    link.claim.reject(error);
    link.posted.reject(error);
    link.queued.abort();
    link.released.resolve();
    if (StoreHeldError.decode(error) !== undefined) this.hear();
    if (link.departed) return;
    link.worker.close?.();
    link.worker.terminate?.();
  }

  protected override owned(runner: string | undefined): void {
    this.owner = runner;
  }

  /** {@link Suspended} */
  protected override carries(error: Error | undefined): boolean {
    return this.state === "suspended" || StoreHeldError.decode(error) !== undefined;
  }

  protected override get acknowledges(): boolean {
    return true;
  }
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
