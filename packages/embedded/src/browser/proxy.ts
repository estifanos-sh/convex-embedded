import { failed } from "../runtime/connection";
import type { ConvexEmbeddedRemoteOptions, EmbeddedAuthState } from "../runtime/client";
import { EmbeddedClosedError, EmbeddedError, EmbeddedNotOpenError } from "../lib/error";
import { randomId } from "../lib/random";
import { storageOwnerLockName, workerName } from "./coordinator/protocol";
import { runtimeScope, type BundleIdentity } from "../worker/identity";
import { Opfs } from "./opfs";
import { Program } from "./program";
import type { EmbeddedWorker, RuntimeIdentity, WorkerResponse } from "../worker/protocol";
import { asError, PortRunner, type Link as PortLink } from "../worker/port";
import { record } from "../lib/record";
import { browserStorageId, browserStoragePath } from "./storage";
import { Once } from "../lib/once";

export interface WorkerRunnerInit {
  bundle: BundleIdentity;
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
interface Link extends PortLink {
  owner: boolean;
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
 * the device's `online` and `offline` events are forwarded to the worker's remote.
 */
export class WorkerRunner extends PortRunner<Link> {
  private runtime: RuntimeIdentity | undefined;
  private networkOnline: boolean | undefined;
  private readonly closing = new Once();
  /** Every runner id this page's workers took: a session's page is named by one of them. */
  private readonly mine = new Set<string>();
  /** The leader of the term this page last heard from, and the runner whose page holds its session. */
  private ownership: { leader?: string; owner?: string } = {};
  private readonly listeners = new Map<BrowserEvent, () => void>();
  /** The worker started at construction, until the first generation takes it. */
  private started: EmbeddedWorker | undefined;
  /**
   * The artifact, compiled once this page first holds storage: a follower's page never uses one,
   * and no browser can hand a module to another tab. Resolves `undefined` once a compile failed.
   */
  private compiled: Promise<Program | undefined> | undefined;
  private readonly global: BrowserGlobal = globalThis;

  constructor(
    private readonly init: WorkerRunnerInit,
    auth?: EmbeddedAuthState,
  ) {
    super(auth);
    // The worker starts with the client, so an open finds its script loaded; it touches no origin
    // storage. A worker that cannot start is reported by `open`.
    try {
      this.started = WorkerRunner.source();
    } catch {}
    const suspend = () => this.suspend();
    const resume = () => void this.resume();
    this.listeners.set("freeze", suspend);
    this.listeners.set("pagehide", suspend);
    this.listeners.set("pageshow", resume);
    this.listeners.set("resume", resume);
    if (init.remote !== undefined) {
      this.listeners.set("online", () => this.hint(true));
      this.listeners.set("offline", () => this.hint(false));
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
      await this.request(link, { op: "reset" });
      return;
    }
    await this.end();
    await new Opfs().delete(browserStoragePath(this.runtime?.storageId ?? browserStorageId()));
  }

  /** Tells the worker's remote the device's network hint, now and after every resume. */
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
    for (const [watchId, watch] of this.watches) {
      if (this.link && watch.started) this.closeWatch(this.link, watchId);
      watch.started = false;
    }
    // A frozen page's tasks may never run again, so no flush or close could be awaited here, and
    // none is needed: every acknowledged commit's frame is already written to its OPFS file, which
    // outlives the worker (docs/laws/settlement.md). Only an in-memory store's bytes die with it.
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
      await this.network(this.networkOnline).catch(() => undefined);
    }
  }

  /** Idempotent: every call answers what the one close did. */
  close(): Promise<void> {
    return this.closing.run(() => {
      this.state = "closed";
      for (const [type, listener] of this.listeners)
        this.global.removeEventListener?.(type, listener);
      return this.end();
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
    this.shared.clear();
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
    const { runtime: identity } = this;
    if (identity === undefined)
      throw new EmbeddedNotOpenError("ConvexEmbeddedClient has not been opened.");
    const worker = this.started ?? WorkerRunner.source();
    this.started = undefined;
    const runnerId = randomId("runner");
    const lock = workerName(runtimeScope(identity), runnerId);
    const { owner } = this.ownership;
    const held = owner !== undefined && this.mine.has(owner);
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
    link.posted.promise.catch(() => undefined);
    const { init, auth } = this;
    link.ready = link.claim.promise.then(async (storageOwner) => {
      link.owner = storageOwner;
      const compiling = storageOwner ? this.program() : undefined;
      const answered = this.request(link, {
        identity,
        op: "init",
        runnerId: link.runnerId,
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
      });
      link.posted.resolve();
      if (compiling !== undefined) void compiling.then((program) => this.hand(link, program));
      const localConfigured = await answered;
      this.local.configured = localConfigured === true;
      if (this.observed) this.observe(link);
    });
    link.ready.catch((error: unknown) => this.fail(link, asError(error)));
    // The session this page's replaced worker held passed to another page when it ended.
    if (held)
      void link.ready.then(
        () => {
          if (this.link === link) this.remote.handoff.write("owned");
        },
        () => undefined,
      );
    this.claim(link, identity);
    return link;
  }

  /**
   * Notes the leader of the term a frame came from. On a new term the session starts unclaimed:
   * the page whose claim held it under the old leader claims it again, and when that page went
   * with the old leader, every page may.
   */
  protected override lead(leader: string | undefined): void {
    if (leader === undefined || leader === this.ownership.leader) return;
    const { leader: previous, owner } = this.ownership;
    this.ownership = { leader };
    if (previous === undefined || owner === undefined) return;
    if (this.mine.has(owner)) this.remote.handoff.write("owned");
    else if (owner === previous) this.remote.handoff.write("orphaned");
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
              metadata: program.metadata,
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
    link.worker.close?.();
    link.worker.terminate?.();
  }

  protected override owned(leader: string, runner: string | undefined): void {
    this.lead(leader);
    this.ownership.owner = runner;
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
