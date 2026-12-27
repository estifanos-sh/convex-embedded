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
import { PortRunner, type TypedLink, type RunnerState } from "../worker/port";
import { record } from "../lib/record";
import { browserStorageId, browserStoragePath } from "./storage";
import { Carrier } from "./carrier";
import { Inline } from "./inline";
import { Stage, type Left, type Stamp } from "./stage";
import type { AuthSource } from "../storage/types";
import type { Again, Reset } from "../../../../docs/spec/storage/opfs.md";
import type {
  Carried,
  Failover,
  Leader,
  Leave,
  Receipt,
  Stranded,
  Suspended,
  Tokens,
} from "../../../../docs/spec/runtime/tabs.yaml";
import type { Quota, Staged, Stamped } from "../../../../docs/spec/storage/stage.yaml";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";
import type { Edges } from "../../../../docs/spec/storage/durability.md";
import type {
  Compiled,
  Departed,
  Erased,
  Generations,
  Leased,
  Online,
  Promoted,
  Sought,
} from "../../../../docs/spec/runtime/browser.yaml";
import type { Closed, Persisted } from "../../../../docs/spec/runtime/client.yaml";

export interface WorkerRunnerInit {
  bundle: BundleIdentity;
  functions: Functions;
  remote?: ConvexEmbeddedRemoteOptions;
}

/** {@link Generations} */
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

/** {@link Generations} {@link Leader} {@link Failover} */
interface Link extends TypedLink<Link> {
  owner: boolean;
  /** {@link Departed} */
  departed: boolean;
  readonly claim: PromiseWithResolvers<boolean>;
  readonly posted: PromiseWithResolvers<void>;
  readonly queued: AbortController;
  readonly released: PromiseWithResolvers<void>;
  /** {@link Leased} */
  readonly lock: string;
  /** {@link Generations} */
  port: Pick<EmbeddedWorker, "close" | "postMessage" | "terminate">;
  stop: () => void;
}

declare const Worker:
  | undefined
  | (new (url: URL, options: { name?: string; type: "module" }) => EmbeddedWorker);

/** {@link Stamped} */
interface Run {
  readonly source: AuthSource | undefined;
  readonly stamp: Stamp;
}

/** {@link Generations} {@link Again} {@link Shown} {@link Edges} */
export class WorkerRunner extends PortRunner<Link> {
  readonly woken = new Signal<number>(0);
  /** {@link Persisted} */
  readonly persisted = new Signal(false);
  private runtime: RuntimeIdentity | undefined;
  private networkOnline: boolean | undefined;
  /** {@link Generations} */
  private readonly mine = new Set<string>();
  /** {@link Generations} {@link Tokens} */
  private owner: string | undefined;
  private readonly listeners = new Map<BrowserEvent, () => void>();
  /** {@link Sought} {@link Promoted} */
  private floor: string | undefined;
  /** {@link Compiled} */
  private compiled: Promise<WebAssembly.Module | undefined> | undefined;
  private readonly global: BrowserGlobal = globalThis;
  /** {@link Receipt}; {@link Stranded} */
  private grant:
    | { kind: "unasked" }
    | { kind: "asked"; lock: Promise<void>; asking: AbortController }
    | { kind: "held"; lock: Promise<void> }
    | { kind: "lapsed" } = { kind: "unasked" };
  /** {@link Staged} {@link Stamped} */
  private readonly waiting = new Map<string, () => void>();
  private readonly leaving = new AbortController();
  private readonly left = Promise.withResolvers<void>();
  private generation = 0;
  private hearing: readonly Peer[] = [];
  /** {@link Stranded} */
  private staging: Stage | undefined;
  /** {@link Stamped} {@link Quota} */
  private stance:
    | { kind: "unstamped"; epoch: number }
    | { kind: "unfetched"; epoch: number; error: Error }
    | { kind: "unwritten"; epoch: number; stamp: Stamp }
    | { kind: "refused"; epoch: number; stamp: Stamp; error: Error }
    | { kind: "stamped"; epoch: number; stamp: Stamp } = { kind: "unstamped", epoch: 0 };
  /** {@link Stamped} */
  private store: string | undefined;
  /** {@link Stamped} */
  private known: Promise<void> = Promise.resolve();
  /** {@link Carried} */
  private readonly queued = new Set<string>();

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

  /** {@link Stranded} {@link Staged} {@link Stamped} {@link Quota} */
  protected override stage(
    mutationId: string,
    path: string,
    args: Record<string, unknown>,
    staged: (refused: Error | undefined) => void,
  ): void {
    const { client } = this;
    const write = () => {
      const { stance, staging } = this;
      if (staging === undefined)
        throw new EmbeddedInvariantError("ConvexEmbeddedClient stage has not been opened.");
      switch (stance.kind) {
        case "unstamped":
          throw new EmbeddedInvariantError("ConvexEmbeddedClient stage epoch is unstamped.");
        case "unfetched":
          throw stance.error;
        case "unwritten":
        case "refused": {
          const refused = this.record(staging, stance.epoch, stance.stamp);
          if (refused !== undefined) throw refused;
          break;
        }
        case "stamped":
          break;
      }
      if (client !== this.client) staging.stamp(client, stance.epoch, stance.stamp);
      staging.write({ mutationId, path, args, epoch: stance.epoch });
    };
    const settle = () => {
      try {
        write();
      } catch (error) {
        staged(asError(error));
        return;
      }
      staged(undefined);
    };
    if (this.unwaited) settle();
    else this.waiting.set(mutationId, settle);
  }

  protected override unstage(mutationId: string): void {
    this.waiting.delete(mutationId);
    this.staging?.remove(mutationId);
  }

  /** {@link Staged} */
  private unwait(): void {
    if (!this.unwaited) return;
    const waiting = [...this.waiting.values()];
    this.waiting.clear();
    for (const settle of waiting) settle();
  }

  /** {@link Stamped} */
  protected override untokened(error: Error): void {
    const { stance } = this;
    if (stance.kind !== "unstamped") return;
    const unfetched = () => {
      this.stance = { kind: "unfetched", epoch: stance.epoch, error };
      this.unwait();
    };
    void this.identity.read().then(
      (read) => {
        if (this.stance !== stance) return;
        if (read === undefined || read.identity === null) unfetched();
        else this.stamp({ store: read.identityKey });
      },
      () => {
        if (this.stance === stance) unfetched();
      },
    );
  }

  /** {@link Receipt} */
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
    return this.grant.kind === "held" && this.stance.kind !== "unstamped";
  }

  /** {@link Stamped} */
  protected override tokened(token: string | null, forced: boolean): void {
    if ((token === null || token === "") && !forced) return;
    const stamp = (token === null ? undefined : Stage.bearer(token)) ?? { out: true as const };
    const { stance } = this;
    if (stance.kind !== "stamped" || !Stage.same(stance.stamp, stamp)) {
      if ("stamp" in stance && !Stage.same(stance.stamp, stamp))
        this.stance = { kind: "unstamped", epoch: stance.epoch + 1 };
      this.stamp(stamp);
    }
    this.seek();
  }

  private stamp(stamp: Stamp): void {
    const { epoch } = this.stance;
    if (this.staging === undefined) {
      this.stance = { kind: "unwritten", epoch, stamp };
      return;
    }
    this.record(this.staging, epoch, stamp);
    this.unwait();
  }

  /** {@link Stamped} {@link Quota} */
  private record(staging: Stage, epoch: number, stamp: Stamp): Error | undefined {
    try {
      staging.stamp(this.client, epoch, stamp);
    } catch (error) {
      const refused = asError(error);
      this.stance = { kind: "refused", epoch, stamp, error: refused };
      return refused;
    }
    this.stance = { kind: "stamped", epoch, stamp };
    return undefined;
  }

  /** {@link Carried} */
  protected override attached(): void {
    this.known = this.identity
      .read()
      .then((read) => {
        if (read === undefined) return;
        this.store = read.identityKey;
        if (this.stance.epoch === 0 && this.stance.kind !== "stamped")
          this.stamp({ store: read.identityKey });
      })
      .catch(() => undefined);
    this.seek();
  }

  /** {@link Carried} */
  private seek(): void {
    for (const client of this.scan().keys()) if (client !== this.client) this.take(client);
  }

  protected override attend(client: string): void {
    this.take(client);
  }

  /** {@link Staged} */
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

  /** {@link Carried} */
  private take(
    client: string,
    orphans = new Map<string, { resolve(value: unknown): void; reject(error: unknown): void }>(),
  ): void {
    const { runtime } = this;
    const locks = this.global.navigator?.locks;
    if (runtime === undefined || locks === undefined) return;
    if (this.queued.has(client) && orphans.size === 0) return;
    this.queued.add(client);
    void locks
      .request(clientName(runtimeScope(runtime), client), { signal: this.leaving.signal }, () => {
        this.queued.delete(client);
        return this.carried(client, runtime, orphans);
      })
      .catch(() => undefined)
      .finally(() => {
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
    if (left === undefined || left.frames.length === 0) return this.lost(client, stage);
    const found = left;
    await this.known;
    const staged = found.frames.map(({ mutationId }) => mutationId);
    for (const [epoch, run] of this.runnable(found)) {
      const install = run?.source === undefined ? run : await this.vouched(run.source, run.stamp);
      if (install === "renamed") continue;
      const frames = found.frames.filter((frame) => frame.epoch === epoch);
      const carrier = new Carrier({
        client,
        frames,
        identity: runtime,
        ...(install === undefined ? {} : { install }),
        locks,
        persisted: this.persisted,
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
    if (left === undefined || left.frames.length === 0) this.lost(client, stage);
  }

  /** {@link Carried} */
  private lost(client: string, stage: Stage): void {
    stage.unstamp(client);
    this.serving?.port.postMessage({ client, id: this.nextId++, mutationIds: [], op: "keep" });
  }

  /** {@link Stamped} */
  private runnable(left: Left): Map<number, Run | undefined> {
    const runnable = new Map<number, Run | undefined>();
    const epochs = [...new Set(left.frames.map(({ epoch }) => epoch))].sort((a, b) => a - b);
    for (const epoch of epochs) {
      const stamp = left.stamps.get(epoch);
      if (stamp === undefined) continue;
      if ("out" in stamp) runnable.set(epoch, { source: undefined, stamp });
      else if ("store" in stamp) {
        if (stamp.store === this.store) runnable.set(epoch, undefined);
      } else if ("stamp" in this.stance && Stage.same(stamp, this.stance.stamp))
        runnable.set(epoch, { source: this.source, stamp });
    }
    return runnable;
  }

  /** {@link Stamped} {@link Carried} */
  private async vouched(
    source: AuthSource,
    stamp: Stamp,
  ): Promise<{ source: AuthSource } | "renamed"> {
    const vouch = async (forceRefreshToken: boolean): Promise<string> => {
      const token = await source.token(forceRefreshToken);
      const named = token === null ? undefined : Stage.bearer(token);
      if (token === null || named === undefined || !Stage.same(named, stamp))
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "The token names another account than the carried call's, or none.",
        );
      return token;
    };
    let first: string | undefined;
    try {
      first = await vouch(false);
    } catch {
      return "renamed";
    }
    const token = (forceRefreshToken: boolean): Promise<string> => {
      const read = first;
      first = undefined;
      return read === undefined || forceRefreshToken
        ? vouch(forceRefreshToken)
        : Promise.resolve(read);
    };
    const { sourced } = source;
    return { source: { sourced, token, take: () => undefined, change: () => undefined } };
  }

  private remote(identity: RuntimeIdentity): RemoteInit | undefined {
    const { remote } = this.init;
    return remote === undefined
      ? undefined
      : {
          authRefreshTokenLeewaySeconds: remote.authRefreshTokenLeewaySeconds,
          convexClientHeader: remote.convexClientHeader,
          moduleGraphHash: identity.moduleGraphHash,
          contractId: identity.contractId,
          schemaHash: identity.schemaHash,
          url: remote.url,
          ...(this.networkOnline === false ? { offline: true } : {}),
        };
  }

  /** {@link Carried} */
  private relapse(): void {
    if (this.grant.kind !== "lapsed") return;
    this.grant = { kind: "unasked" };
    const old = this.client;
    const orphans = this.rotate();
    if ("stamp" in this.stance) this.stamp(this.stance.stamp);
    this.take(old, orphans);
  }

  /** {@link Generations} */
  async open(): Promise<void> {
    const opfs = new Opfs();
    const persisted = await opfs.persisted();
    this.persisted.write(persisted);
    this.ensureOpen();
    if (this.runtime === undefined) {
      for (const [type, listener] of this.listeners)
        this.global.addEventListener?.(type, listener, WorkerRunner.listening(type));
      if (this.init.remote !== undefined && this.global.navigator?.onLine === false)
        this.networkOnline = false;
    }
    if (this.state.kind === "failed") this.state = { kind: "unopened" };
    let link: Link;
    try {
      this.runtime = this.init.bundle.runtime(browserStorageId());
      this.staging ??= Stage.open(runtimeScope(this.runtime));
      if (this.stance.kind === "unwritten") this.stamp(this.stance.stamp);
      if (!persisted) void opfs.persist().then((granted) => this.persisted.write(granted));
      link = this.spawn();
    } catch (error) {
      this.abandon(asError(error));
      throw error;
    }
    this.state = { kind: "live", link, forgone: false };
    await this.opened(link);
  }

  /** {@link Erased} {@link Reset} */
  async reset(): Promise<void> {
    await this.prune();
    const link = this.live;
    if (link !== undefined && this.ended(link) === undefined)
      return this.request(link, { op: "reset" }, true).then(() => undefined);
    return this.erase(this.nextId);
  }

  /** {@link Carried} {@link Reset} */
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
    else if (this.held) this.woken.write(this.woken.get() + 1);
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

  /** {@link Online} */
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

  /** {@link Shown} */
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
    // docs/spec/runtime/browser.yaml, Generations; docs/spec/storage/opfs.md, Depart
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

  /** {@link Generations} */
  close(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed") return Promise.resolve();
    const forgone = state.kind !== "unopened" && state.forgone;
    const done = Promise.withResolvers<void>();
    this.state = { kind: "fenced", link: this.link, forgone, done: done.promise };
    new Promise<void>((resolve) => {
      this.unask();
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

  /** {@link Closed} */
  override forgo(): void {
    super.forgo();
    this.unask();
  }

  /** {@link Closed} */
  private unask(): void {
    if (this.grant.kind === "asked") this.grant.asking.abort(new EmbeddedClosedError());
  }

  /** {@link Generations} */
  private async end(): Promise<void> {
    for (const watch of this.watches.values()) watch.state = "stopped";
    this.watches.clear();
    const link = this.link;
    if (!link) return;
    // docs/spec/runtime/browser.yaml, Generations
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

  /** {@link Generations} */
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
      reported: { keys: false, peers: false },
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
          ...(this.landed === undefined ? {} : { landed: this.landed }),
        });
        this.sent(link);
        link.posted.resolve();
        if (compiling !== undefined) void compiling.then((program) => this.hand(link, program));
        this.linked(link, await answered);
      },
    );
    link.ready.catch((error: unknown) => this.fail(link, asError(error)));
    if (owner) link.claim.resolve(true);
    else this.claim(link, identity);
    return link;
  }

  /** {@link Generations} */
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

  /** {@link Receipt} */
  private hold(identity: RuntimeIdentity): Promise<void> {
    if (this.grant.kind === "lapsed") this.relapse();
    if (this.grant.kind === "asked" || this.grant.kind === "held") return this.grant.lock;
    const asking = new AbortController();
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
        .request(clientName(runtimeScope(identity), this.client), { signal: asking.signal }, () => {
          this.grant = { kind: "held", lock };
          this.unwait();
          resolve();
          return this.left.promise;
        })
        .then(lapse, (error: unknown) => {
          lapse();
          reject(error);
        });
    });
    this.grant = { kind: "asked", lock, asking };
    return lock;
  }

  /** {@link Generations} {@link Leader} */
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

  /** {@link Compiled} */
  private program(): Promise<WebAssembly.Module | undefined> {
    this.compiled ??= Program.compile().catch(() => undefined);
    return this.compiled;
  }

  /** {@link Leave} */
  private static listening(type: BrowserEvent): Capture {
    return { capture: type === "freeze" || type === "resume" };
  }

  // docs/spec/runtime/browser.yaml, Generations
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

  /** {@link Leader} */
  private inline(): Inline {
    return new Inline(
      this.init.bundle,
      requiredLockManager(this.global.navigator?.locks),
      requiredChannels(this.global.BroadcastChannel),
    );
  }

  /** {@link Compiled} */
  private hand(link: Link, module: WebAssembly.Module | undefined): void {
    if (this.ended(link) !== undefined) return;
    link.port.postMessage({
      id: this.nextId++,
      op: "program",
      ...(module === undefined ? {} : { program: { module } }),
    });
  }

  /** {@link Failover} */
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

  /** {@link Leased} */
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
