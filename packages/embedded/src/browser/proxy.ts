import { failed } from "../client/connection";
import type { ConvexEmbeddedRemoteOptions } from "../client/client";
import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvariantError,
  IndeterminateMutationError,
  StoreHeldError,
  asError,
} from "../lib/error";
import { Signal } from "../lib/signal";
import { randomId } from "../lib/random";
import {
  channelName,
  clientName,
  compareFence,
  storageOwnerLockName,
  workerName,
  type BroadcastChannelLike,
  type Message,
} from "./coordinator/protocol";
import { Peer } from "./coordinator/peer";
import { requiredChannels, requiredLockManager } from "./coordinator/runtime";
import { runtimeScope, type BundleIdentity } from "../worker/identity";
import type { Functions } from "../client/described";
import { Opfs } from "./opfs";
import { Program } from "./program";
import type {
  EmbeddedWorker,
  RemoteInit,
  RuntimeIdentity,
  WorkerResponse,
} from "../worker/protocol";
import { PortRunner, type Link as PortLink, type RunnerState } from "../worker/port";
import { record } from "../lib/record";
import { browserStorageId, browserStoragePath } from "./storage";
import { Carrier } from "./carrier";
import { Inline } from "./inline";
import { Stage, type Left, type Stamp } from "./stage";
import type { AuthSource } from "../storage/types";
import type { Again, Written } from "../../../../docs/spec/storage/opfs.md";
import type {
  Carried,
  Failover,
  Leader,
  Leave,
  Receipt,
  Stranded,
  Suspended,
} from "../../../../docs/spec/runtime/tabs.yaml";
import type { Stamped } from "../../../../docs/spec/storage/stage.yaml";
import type { Edges } from "../../../../docs/spec/storage/durability.md";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";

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

interface Capture {
  readonly capture: boolean;
}

export interface BrowserGlobal {
  BroadcastChannel?: new (name: string) => BroadcastChannelLike;
  addEventListener?: (type: BrowserEvent, callback: () => void, options: Capture) => void;
  document?: { visibilityState?: string };
  navigator?: { onLine?: boolean; locks?: PageLockManager };
  removeEventListener?: (type: BrowserEvent, callback: () => void, options: Capture) => void;
}

/**
 * One generation: the page's claim on its storage-owner lock, the coordinator it opened once the
 * claim answered, and the init it answered. `claim` answers whether the page owned storage when it
 * first asked: an owner's coordinator runs in the dedicated worker that holds the store, a
 * follower's in the page ({@link Leader}); a follower keeps `queued` requesting the lock, and the
 * grant moves its calls to an owner's generation ({@link Failover}), which holds the lock until
 * `released`. `posted` settles once the init is on its way.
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
  /** The coordinator's port: none until the claim answered, which frames before it never reach. */
  port: Pick<EmbeddedWorker, "close" | "postMessage" | "terminate">;
  stop: () => void;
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
 * A page that turns hidden fences the store ({@link Edges}) and tells its worker, so a visible
 * page's provider holds the replication session; it stays attached and its queries run
 * ({@link Shown}).
 */
export class WorkerRunner extends PortRunner<Link> {
  readonly woken = new Signal<void>(undefined);
  private runtime: RuntimeIdentity | undefined;
  private networkOnline: boolean | undefined;
  /** Every runner id this page's workers took: a session's page is named by one of them. */
  private readonly mine = new Set<string>();
  /** The runner whose page's provider holds the session of the term this page last heard from. */
  private owner: string | undefined;
  private readonly listeners = new Map<BrowserEvent, () => void>();
  /** The newest fence this page's coordinators heard, which its store's next worker rises above. */
  private floor: string | undefined;
  /**
   * The artifact, compiled once this page first holds storage: a follower's page never uses one,
   * and no browser can hand a module to another tab. Resolves `undefined` once a compile failed.
   */
  private compiled: Promise<WebAssembly.Module | undefined> | undefined;
  private readonly global: BrowserGlobal = globalThis;
  /** {@link Receipt}; {@link Stranded} */
  private grant:
    | { kind: "unasked" }
    | { kind: "asked"; lock: Promise<void> }
    | { kind: "held"; lock: Promise<void> }
    | { kind: "lapsed" } = { kind: "unasked" };
  /**
   * The frames of calls made before the client's lock was granted or their epoch stamped, by
   * mutation id, staged in the task that ends the wait ({@link Stamped}).
   */
  private readonly waiting = new Map<string, () => void>();
  private readonly leaving = new AbortController();
  private readonly left = Promise.withResolvers<void>();
  private generation = 0;
  private hearing: readonly Peer[] = [];
  /** {@link Stranded} */
  private staging: Stage | undefined;
  /** {@link Stamped} */
  private stance:
    | { kind: "unstamped"; epoch: number }
    | { kind: "stamped"; epoch: number; stamp: Stamp } = { kind: "unstamped", epoch: 0 };
  /** The partition key the store's own identity stood in when the page last read it. */
  private store: string | undefined;
  /** Settles once the page read where the store's identity stands since its worker attached. */
  private known: Promise<void> = Promise.resolve();
  /** The ended clients this page carries, or waits on the lock of to carry. */
  private readonly carrying = new Set<string>();

  constructor(private readonly init: WorkerRunnerInit) {
    super();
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
      if (!this.hidden) this.wake();
      else if (this.live !== undefined) this.flush().catch(() => undefined);
      this.show().catch(() => undefined);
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

  /**
   * {@link Stranded}: written in the call's task once the page holds its client's lock and its
   * epoch is stamped, so no page can take a live page's frames and none is staged unstamped; a
   * call made before is staged, under the epoch then stamped, in the task that ends the wait.
   */
  protected override stage(
    mutationId: string,
    path: string,
    args: Record<string, unknown>,
    refuse: (error: Error) => void,
  ): void {
    const { client } = this;
    const write = () => {
      const { stance } = this;
      if (client !== this.client && stance.kind === "stamped")
        this.staging?.stamp(client, stance.epoch, stance.stamp);
      this.staging?.write({ mutationId, path, args, epoch: stance.epoch });
    };
    if (this.unwaited) return write();
    this.waiting.set(mutationId, () => {
      try {
        write();
      } catch (error) {
        refuse(asError(error));
      }
    });
  }

  protected override unstage(mutationId: string): void {
    this.waiting.delete(mutationId);
    this.staging?.remove(mutationId);
  }

  /** Stages every waiting frame once the client's lock is held and its epoch stamped. */
  private unwait(): void {
    if (!this.unwaited) return;
    const waiting = [...this.waiting.values()];
    this.waiting.clear();
    for (const write of waiting) write();
  }

  /** {@link Receipt}: every frame the page's client left staged keeps its receipt too. */
  protected override awaited(): string[] {
    const awaited = new Set(super.awaited());
    for (const { mutationId } of this.scan().get(this.client)?.frames ?? [])
      awaited.add(mutationId);
    return [...awaited];
  }

  /** {@link Stamped} */
  protected override installing(source: AuthSource | undefined): void {
    this.stance = { kind: "unstamped", epoch: this.stance.epoch + 1 };
    if (source === undefined) this.stamp({ out: true });
  }

  private get unwaited(): boolean {
    return this.grant.kind === "held" && this.stance.kind === "stamped";
  }

  private get stamped(): Stamp | undefined {
    return this.stance.kind === "stamped" ? this.stance.stamp : undefined;
  }

  /**
   * {@link Stamped}: a token naming another subject than the epoch's begins another epoch; one that
   * is not a JWT naming an issuer and subject runs signed out, as the deployment refuses it.
   */
  protected override tokened(token: string | null): void {
    const stamp = (token === null ? undefined : Stage.bearer(token)) ?? { out: true as const };
    const { stance } = this;
    if (stance.kind === "stamped" && Stage.same(stance.stamp, stamp)) return;
    if (stance.kind === "stamped") this.stance = { kind: "unstamped", epoch: stance.epoch + 1 };
    this.stamp(stamp);
  }

  private stamp(stamp: Stamp): void {
    const { epoch } = this.stance;
    this.stance = { kind: "stamped", epoch, stamp };
    try {
      this.staging?.stamp(this.client, epoch, stamp);
    } catch {}
    this.unwait();
  }

  /** Each other client the stage holds frames of is carried once its page ends ({@link Carried}). */
  protected override attached(): void {
    this.known = this.identity
      .read()
      .then((read) => {
        if (read === undefined) return;
        this.store = read.identityKey;
        if (this.stance.epoch === 0 && this.stance.kind === "unstamped")
          this.stamp({ store: read.identityKey });
      })
      .catch(() => undefined);
    for (const client of this.scan().keys()) if (client !== this.client) this.take(client);
  }

  protected override attend(client: string): void {
    this.take(client, true);
  }

  /** One pass over the stage; a key it cannot decode is reported and removed. */
  private scan(): Map<string, Left> {
    const stage = this.staging;
    if (stage === undefined) return new Map();
    const { clients, damaged } = stage.scan();
    for (const key of damaged) {
      const span = this.trace.open("stage.damaged", { key });
      this.trace.close(
        span,
        new EmbeddedError("EMBEDDED_STORE_INCOMPATIBLE", "A staged frame could not be read."),
      );
      stage.drop(key);
    }
    return clients;
  }

  /**
   * {@link Carried}: takes `client`'s lock, granted once its page ended, and in the grant reads its
   * frames and carries each group a stamp this page can run as; with none left, its receipts go.
   * `orphans` are this page's own calls of a client it left, each settled by its frame's answer.
   */
  private take(
    client: string,
    told = false,
    orphans = new Map<string, { resolve(value: unknown): void; reject(error: unknown): void }>(),
  ): void {
    const { runtime } = this;
    const locks = this.global.navigator?.locks;
    if (runtime === undefined || locks === undefined) return;
    if (this.carrying.has(client) && !told && orphans.size === 0) return;
    this.carrying.add(client);
    void locks
      .request(clientName(runtimeScope(runtime), client), { signal: this.leaving.signal }, () =>
        this.carried(client, runtime, orphans),
      )
      .catch(() => undefined)
      .finally(() => {
        this.carrying.delete(client);
        for (const orphan of orphans.values()) orphan.reject(new IndeterminateMutationError());
      });
  }

  private async carried(
    client: string,
    runtime: RuntimeIdentity,
    orphans: Map<string, { resolve(value: unknown): void; reject(error: unknown): void }>,
  ): Promise<void> {
    const stage = this.staging;
    const locks = this.global.navigator?.locks;
    if (stage === undefined || locks === undefined) return;
    let left = this.scan().get(client);
    if (left === undefined || left.frames.length === 0) {
      stage.unstamp(client);
      const link = this.serving;
      link?.port.postMessage({ client, id: this.nextId++, mutationIds: [], op: "keep" });
      return;
    }
    const found = left;
    await this.known;
    const staged = found.frames.map(({ mutationId }) => mutationId);
    for (const [epoch, install] of this.runnable(found)) {
      const frames = found.frames.filter((frame) => frame.epoch === epoch);
      const carrier = new Carrier({
        client,
        frames,
        identity: runtime,
        ...(install === undefined ? {} : { install }),
        locks,
        remote: this.remote(runtime),
        stage,
        staged,
        start: () => this.inline(),
        storagePath: browserStoragePath(runtime.storageId),
      });
      const answers = carrier.carry(this.leaving.signal);
      for (const [mutationId, answer] of answers) {
        const orphan = orphans.get(mutationId);
        if (orphan === undefined) continue;
        orphans.delete(mutationId);
        answer.then(
          (value) => orphan.resolve(value),
          (error: unknown) => orphan.reject(error),
        );
      }
      await Promise.allSettled(answers.values());
      await carrier.close();
      left = this.scan().get(client);
    }
    if (left === undefined || left.frames.length === 0) stage.unstamp(client);
  }

  /**
   * {@link Stamped}: the epochs of `left` this page can run as, in order, and the source each
   * runs under: signed out always, a token's subject only as this page's own, the store's
   * identity only while it stands where it stood. A frame of an epoch no stamp names stays.
   */
  private runnable(left: Left): Map<number, { source: AuthSource | undefined } | undefined> {
    const runnable = new Map<number, { source: AuthSource | undefined } | undefined>();
    const epochs = [...new Set(left.frames.map(({ epoch }) => epoch))].sort((a, b) => a - b);
    for (const epoch of epochs) {
      const stamp = left.stamps.get(epoch);
      if (stamp === undefined) continue;
      if ("out" in stamp) runnable.set(epoch, { source: undefined });
      else if ("store" in stamp) {
        if (stamp.store === this.store) runnable.set(epoch, undefined);
      } else if (this.stamped !== undefined && Stage.same(stamp, this.stamped))
        runnable.set(epoch, { source: this.source });
    }
    return runnable;
  }

  private remote(identity: RuntimeIdentity): RemoteInit | undefined {
    const { remote } = this.init;
    return remote === undefined
      ? undefined
      : {
          convexClientHeader: remote.convexClientHeader,
          moduleGraphHash: identity.moduleGraphHash,
          contractId: identity.contractId,
          schemaHash: identity.schemaHash,
          url: remote.url,
          ...(this.networkOnline === false ? { offline: true } : {}),
        };
  }

  /**
   * {@link Carried}: a page whose client lock the browser let go of while it lived (WebKit's
   * back-forward cache) takes another client before its next worker; whoever holds the old one's
   * lock, this page first, carries its frames, and each of its calls settles by its frame's answer.
   */
  private relapse(): void {
    if (this.grant.kind !== "lapsed") return;
    this.grant = { kind: "unasked" };
    const old = this.client;
    const orphans = this.rotate();
    const { stamped } = this;
    if (stamped !== undefined) this.stamp(stamped);
    this.take(old, true, orphans);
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
    if (this.state.kind === "failed") this.state = { kind: "unopened" };
    let link: Link;
    try {
      this.runtime = this.init.bundle.runtime(browserStorageId());
      this.staging ??= Stage.open(runtimeScope(this.runtime));
      new Opfs().persist();
      link = this.spawn();
    } catch (error) {
      this.abandon(asError(error));
      throw error;
    }
    this.state = { kind: "live", link, forgone: false };
    await this.opened(link);
  }

  /**
   * Deletes the store. A live worker asks its scope's leader, which closes the store, deletes it
   * and reopens it while every tab's worker waits for the new term. Without one (the open failed)
   * the page deletes the files itself, and the next `open` starts fresh.
   */
  async reset(): Promise<void> {
    await this.prune();
    const link = this.live;
    if (link !== undefined && this.ended(link) === undefined)
      return this.request(link, { op: "reset" }, true).then(() => undefined);
    return this.erase(this.nextId);
  }

  /**
   * The frames of every client whose page ended go with the store; a live page's are its live
   * calls, which the reset's next term carries.
   */
  private async prune(): Promise<void> {
    const { runtime, staging } = this;
    const locks = this.global.navigator?.locks;
    if (runtime === undefined || staging === undefined || locks === undefined) return;
    for (const [client, left] of this.scan()) {
      if (client === this.client) continue;
      await locks.request(
        clientName(runtimeScope(runtime), client),
        { ifAvailable: true },
        (lock) => {
          if (lock === null) return;
          for (const { mutationId } of left.frames) staging.remove(mutationId);
          staging.unstamp(client);
        },
      );
    }
  }

  private async erase(before: number): Promise<void> {
    await this.end();
    this.abandon(new EmbeddedClosedError(), before);
    await new Opfs().delete(browserStoragePath(this.runtime?.storageId ?? browserStorageId()));
  }

  get held(): boolean {
    return this.state.kind === "failed" && StoreHeldError.decode(this.state.error) !== undefined;
  }

  private wake(): void {
    if (this.state.kind === "suspended") void this.resume();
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
    const link = this.live;
    if (!link) return;
    await link.ready;
    await this.send(link, { online, op: "network" });
  }

  private get hidden(): boolean {
    return this.global.document?.visibilityState === "hidden";
  }

  /** {@link Shown}: each worker's init says whether the page is hidden, and this every change. */
  private async show(): Promise<void> {
    const link = this.live;
    if (!link) return;
    await link.ready;
    await this.send(link, { op: "visibility", visible: !this.hidden });
  }

  suspend(): void {
    const { state } = this;
    if (state.kind !== "live" && state.kind !== "failed" && state.kind !== "unopened") return;
    const forgone = state.kind !== "unopened" && state.forgone;
    for (const watch of this.watches.values())
      if (watch.state !== "stopped") watch.state = "unopened";
    // A frozen page's tasks may never run again, so nothing is awaited here: the worker is told to
    // leave rather than terminated, so it fences and closes the store's files before its store
    // lock goes (`depart`).
    const link = this.link;
    if (link !== undefined) {
      link.departed = true;
      this.deliver(link, { id: this.nextId++, op: "depart" });
    }
    this.terminate(
      new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient worker was suspended."),
      { kind: "suspended", forgone },
    );
  }

  async resume(): Promise<void> {
    const { state } = this;
    if (state.kind !== "suspended") return;
    this.state = { kind: "unopened" };
    this.relapse();
    const link = this.spawn();
    this.state = { kind: "live", link, forgone: state.forgone };
    for (const [watchId, watch] of this.watches) this.startWatch(link, watchId, watch);
    if (this.networkOnline !== undefined) {
      await this.network(this.networkOnline).catch(() => undefined);
    }
  }

  /** Idempotent: every call answers what the one close did. */
  close(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed") return Promise.resolve();
    const forgone = state.kind !== "unopened" && state.forgone;
    const done = Promise.withResolvers<void>();
    this.state = { kind: "fenced", link: this.link, forgone, done: done.promise };
    new Promise<void>((resolve) => {
      this.unhear();
      for (const [type, listener] of this.listeners)
        this.global.removeEventListener?.(type, listener, WorkerRunner.listening(type));
      resolve(this.end());
    })
      .then(
        () => {
          this.state = { kind: "closed" };
        },
        (error: unknown) => {
          this.state = { kind: "fenced", link: undefined, forgone: true, done: done.promise };
          throw error;
        },
      )
      .finally(() => {
        this.abandon(new EmbeddedClosedError());
        this.leaving.abort();
        this.left.resolve();
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  /**
   * Ends the current generation: its watches, and the worker that holds the store. It waits for
   * the worker's close answer, which comes once the leader's store has run its shutdown
   * checkpoint, or for the worker's end (its `error` or `messageerror`, a terminal frame, or its
   * lock released by its death), and rejects with the failure either one names.
   */
  private async end(): Promise<void> {
    for (const watch of this.watches.values()) watch.state = "stopped";
    this.watches.clear();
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
      this.let(link, asError(error));
      throw error;
    }
    this.let(link, new EmbeddedClosedError());
  }

  /** Opens a generation, as the storage owner when the page already holds the lock. */
  private spawn(owner = false): Link {
    this.unhear();
    const { runtime: identity } = this;
    if (identity === undefined)
      throw new EmbeddedInvariantError("ConvexEmbeddedClient has not been opened.");
    const runnerId = randomId("runner");
    const lock = workerName(runtimeScope(identity), runnerId);
    const held = this.owner !== undefined && this.mine.has(this.owner);
    this.mine.add(runnerId);
    const link: Link = {
      claim: Promise.withResolvers<boolean>(),
      departed: false,
      lock,
      owner: false,
      port: { postMessage: () => undefined },
      posted: Promise.withResolvers<void>(),
      queued: new AbortController(),
      ready: Promise.resolve(),
      state: { kind: "unsent" },
      released: Promise.withResolvers<void>(),
      runnerId,
      stop: () => undefined,
    };
    this.adopt(link);
    link.posted.promise.catch(() => undefined);
    const generation = ++this.generation;
    link.ready = Promise.all([link.claim.promise, this.hold(identity)]).then(
      async ([storageOwner]) => {
        const ended = this.ended(link);
        if (ended !== undefined) throw ended;
        this.connect(link, storageOwner ? this.worker() : this.inline());
        link.owner = storageOwner;
        const compiling = storageOwner ? this.program() : undefined;
        const answered = this.request(link, {
          carried: this.handed(link, held),
          client: this.client,
          generation,
          identity,
          op: "init",
          runnerId: link.runnerId,
          remote: this.remote(identity),
          storagePath: browserStoragePath(identity.storageId),
          storageOwner,
          ...(compiling === undefined ? {} : { compiling: true }),
          ...(this.floor === undefined ? {} : { floor: this.floor }),
          ...(this.hidden ? { hidden: true as const } : {}),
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
    if (owner) link.claim.resolve(true);
    else this.claim(link, identity);
    return link;
  }

  /** Hands `link` its coordinator's port, whose frames reach the page while it is current. */
  private connect(link: Link, port: EmbeddedWorker): void {
    const onMessage = (event: { data: WorkerResponse }) => {
      if (this.link === link) this.receive(link, event.data);
      else if (event.data.op === "fence") this.fenced(event.data.fence);
    };
    const onError = (event: unknown) => {
      if (this.link !== link) return;
      const error = workerEventError(event);
      this.connection.write(failed(error));
      this.fail(link, error);
    };
    port.addEventListener("message", onMessage);
    port.addEventListener("error", onError);
    port.addEventListener("messageerror", onError);
    link.port = port;
    link.stop = () => {
      port.removeEventListener("message", onMessage);
      port.removeEventListener("error", onError);
      port.removeEventListener("messageerror", onError);
    };
    port.start?.();
  }

  /**
   * The page's lock on its client, granted before its first worker opens and held until it closes,
   * so a leader that attends it finds the page holding it ({@link Receipt}).
   */
  private hold(identity: RuntimeIdentity): Promise<void> {
    if (this.grant.kind === "lapsed") this.relapse();
    if (this.grant.kind === "asked" || this.grant.kind === "held") return this.grant.lock;
    const lock = new Promise<void>((resolve, reject) => {
      const locks = this.global.navigator?.locks;
      if (!locks) return resolve();
      const lapse = () => {
        const { state, grant } = this;
        if (state.kind === "fenced" || state.kind === "closed") return;
        if ((grant.kind === "asked" || grant.kind === "held") && grant.lock !== lock) return;
        if (grant.kind !== "held") {
          this.grant = { kind: "unasked" };
          return;
        }
        this.grant = { kind: "lapsed" };
        if (state.kind !== "live" && state.kind !== "failed" && state.kind !== "unopened") return;
        this.suspend();
        void this.resume();
      };
      void locks
        .request(
          clientName(runtimeScope(identity), this.client),
          { signal: this.leaving.signal },
          () => {
            this.grant = { kind: "held", lock };
            this.unwait();
            resolve();
            return this.left.promise;
          },
        )
        .then(lapse, (error: unknown) => {
          lapse();
          reject(error);
        });
    });
    this.grant = { kind: "asked", lock };
    return lock;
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
      if (this.ended(link) !== undefined) return;
      link.claim.resolve(true);
      let holder: Link;
      try {
        holder = await this.own(link);
      } catch (error) {
        if (this.link === link) {
          this.connection.write(failed(error));
          this.fail(link, asError(error));
        }
        return;
      }
      await holder.released.promise;
    };
    void locks
      .request(name, { ifAvailable: true }, async (lock) => {
        if (lock !== null) return hold();
        link.claim.resolve(false);
      })
      .then(() => {
        if (this.ended(link) !== undefined || link.owner) return;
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
  private program(): Promise<WebAssembly.Module | undefined> {
    this.compiled ??= Program.compile().catch(() => undefined);
    return this.compiled;
  }

  /** {@link Leave} */
  private static listening(type: BrowserEvent): Capture {
    return { capture: type === "freeze" || type === "resume" };
  }

  // Spelled as `new Worker(new URL(...))` so a bundler serving this entry sees the worker.
  private worker(): EmbeddedWorker {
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

  /** A following coordinator in this page, over the locks and channels the page itself holds. */
  private inline(): Inline {
    return new Inline(
      this.init.bundle,
      requiredLockManager(this.global.navigator?.locks),
      requiredChannels(this.global.BroadcastChannel),
    );
  }

  /** Posts the compiled module, or none when the compile failed; the worker answers nothing. */
  private hand(link: Link, module: WebAssembly.Module | undefined): void {
    if (this.ended(link) !== undefined) return;
    link.port.postMessage({
      id: this.nextId++,
      op: "program",
      ...(module === undefined ? {} : { program: { module } }),
    });
  }

  /**
   * {@link Failover}: the page came to hold storage, so its follower generation ends and the
   * worker that holds the store starts, taking every call, watch and token source the follower
   * held; the returned generation holds the lock from now. One that already owns it keeps it.
   */
  private async own(link: Link): Promise<Link> {
    await link.posted.promise;
    if (link.owner || this.live !== link) return link;
    link.departed = true;
    this.deliver(link, { id: this.nextId++, op: "depart" });
    for (const watch of this.watches.values())
      if (watch.state !== "stopped") watch.state = "unopened";
    const { forgone } = this.state.kind === "live" ? this.state : { forgone: false };
    this.terminate(
      new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient was promoted."),
      { kind: "unopened" },
      true,
    );
    const next = this.spawn(true);
    const { state } = link;
    if (state.kind === "ended") link.state = { kind: "promoted", error: state.error, next };
    this.state = { kind: "live", link: next, forgone };
    for (const [watchId, watch] of this.watches) this.startWatch(next, watchId, watch);
    if (this.networkOnline !== undefined) this.hint(this.networkOnline);
    return next;
  }

  /** {@link Failover} */
  protected override fenced(fence: string): void {
    if (this.floor === undefined || compareFence(fence, this.floor) > 0) this.floor = fence;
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
    link.port.close?.();
    link.port.terminate?.();
  }

  protected override owned(runner: string | undefined): void {
    this.owner = runner;
  }

  /** {@link Suspended} */
  protected override carries(error: Error, state: RunnerState<Link>): boolean {
    return state.kind === "suspended" || StoreHeldError.decode(error) !== undefined;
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
