/** {@link Suspended} {@link Superseded} {@link Receipt} {@link Stranded} */
import { makeFunctionReference } from "convex/server";

import { Coordinator } from "../../src/browser/coordinator/runtime";
import { CURRENT_BROWSER_COORDINATION_CONTRACT_ID } from "../../src/browser/coordinator/contract";
import type {
  BroadcastChannelLike,
  Frame,
  LockManagerLike,
} from "../../src/browser/coordinator/protocol";
import { Carrier } from "../../src/browser/carrier";
import { Inline } from "../../src/browser/inline";
import { WorkerRunner, type BrowserGlobal, type PageLockManager } from "../../src/browser/proxy";
import { EmbeddedClient } from "../../src/client/client";
import { Functions } from "../../src/client/described";
import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInadmissibleError,
  IndeterminateMutationError,
  StoreHeldError,
} from "../../src/lib/error";
import type { Attach } from "../../src/storage/port";
import { BundleIdentity } from "../../src/worker/identity";
import type { InitRequest, WorkerRequest, WorkerResponse } from "../../src/worker/protocol";
import { Worker } from "../../src/worker/runtime";
import type {
  Leave,
  Receipt,
  Stranded,
  Superseded,
  Suspended,
} from "../../../../docs/spec/runtime/tabs.yaml";
import type { Tabs } from "../../../../docs/spec/sync/upgrade.yaml";
import { Signal } from "../../src/lib/signal";
import { Trace } from "../../src/client/trace";
import type { WorkerPage } from "../../src/worker/runtime";

const BUNDLE = new BundleIdentity("m", "s");

/**
 * {@link Tabs}: the build a tab runs, as its frames show it: its bundle, its coordination contract
 * (a tab of another contract sees this build's frames as foreign and they its), and the release
 * its frames name in place of this build's.
 */
interface Build {
  readonly bundle: BundleIdentity;
  readonly foreign: boolean;
  readonly release?: string;
}

const SAME: Build = { bundle: BUNDLE, foreign: false };
const OTHER_CONTRACT = `sha256:${"0".repeat(64)}`;
const FUNCTIONS = new Functions([{ kind: "mutation", name: "notes:add" }]);
const ADD = makeFunctionReference<"mutation", { write: string }, string>("notes:add");

class Tasks {
  private due = 0;

  later(task: () => void): void {
    this.due += 1;
    setImmediate(() => {
      this.due -= 1;
      task();
    });
  }

  async quiet(): Promise<void> {
    for (let calm = 0; calm < 32;) {
      await new Promise((resolve) => setImmediate(resolve));
      calm = this.due === 0 ? calm + 1 : 0;
    }
  }
}

class Channels {
  private readonly open = new Map<string, Set<Handle>>();
  private readonly held = new Map<string, Array<() => void>>();
  private deferred: { part: string; sends: Array<() => void> } | undefined;
  frames = 0;

  constructor(readonly tasks: Tasks) {}

  handle(name: string, owner: string, build: Build = SAME): Handle {
    return this.adopt(new Handle(this, name, owner, build));
  }

  adopt(handle: Handle): Handle {
    const named = this.open.get(handle.name) ?? new Set();
    this.open.set(handle.name, named.add(handle));
    return handle;
  }

  post(from: Handle, frame: Frame): void {
    this.frames += 1;
    const send = () => {
      for (const handle of this.open.get(from.name) ?? []) {
        if (handle === from) continue;
        const data = structuredClone(frame);
        this.tasks.later(() => handle.deliver(data));
      }
    };
    const waiting = this.held.get(from.owner);
    if (waiting !== undefined) waiting.push(send);
    else if (this.deferred !== undefined && from.name.includes(this.deferred.part))
      this.deferred.sends.push(send);
    else send();
  }

  defer(part: string): void {
    this.deferred = { part, sends: [] };
  }

  release(): void {
    const sends = this.deferred?.sends ?? [];
    this.deferred = undefined;
    for (const send of sends) send();
  }

  drop(handle: Handle): void {
    this.open.get(handle.name)?.delete(handle);
  }

  hold(owner: string): void {
    this.held.set(owner, this.held.get(owner) ?? []);
  }

  let(owner: string): void {
    const waiting = this.held.get(owner) ?? [];
    this.held.delete(owner);
    for (const send of waiting) send();
  }

  /** The one open channel whose name ends with `suffix`. */
  named(suffix: string): string | undefined {
    return [...this.open.keys()].find((name) => name.endsWith(suffix));
  }

  kill(owner: string): void {
    for (const named of this.open.values())
      for (const handle of named) if (handle.owner === owner) named.delete(handle);
  }
}

class Handle implements BroadcastChannelLike {
  private readonly listeners = new Set<(event: { data: Frame }) => void>();

  constructor(
    private readonly channels: Channels,
    readonly name: string,
    readonly owner: string,
    private readonly build: Build = SAME,
  ) {}

  addEventListener(_: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.add(callback);
  }

  removeEventListener(_: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.delete(callback);
  }

  postMessage(message: Frame): void {
    const { release = message.release } = this.build;
    this.channels.post(this, { ...this.contract(message), release });
  }

  /** Swaps the two coordination contracts for a tab of the other one, as its frames read. */
  private contract(frame: Frame): Frame {
    if (!this.build.foreign) return frame;
    const ours = frame.coordinationId === CURRENT_BROWSER_COORDINATION_CONTRACT_ID;
    const theirs = frame.coordinationId === OTHER_CONTRACT;
    if (!ours && !theirs) return frame;
    return {
      ...frame,
      coordinationId: ours ? OTHER_CONTRACT : CURRENT_BROWSER_COORDINATION_CONTRACT_ID,
    };
  }

  close(): void {
    this.channels.drop(this);
  }

  deliver(frame: Frame): void {
    const data = this.contract(frame);
    for (const listener of this.listeners) listener({ data });
  }
}

interface Grant {
  readonly owner: string;
  run(): void;
  abort?(): void;
}

class Locks {
  private readonly holders = new Map<string, { owner: string; release: () => void }>();
  private readonly queues = new Map<string, Grant[]>();
  /** Requests whose name holds a prefix, of one owner or of any (`undefined`), wait for `let`. */
  private readonly stalled = new Map<
    string,
    { owner: string | undefined; waiting: Array<() => void> }
  >();
  private readonly unheard = new Map<string, Array<() => void>>();

  constructor(private readonly tasks: Tasks) {}

  private enter(name: string, grant: Grant): void {
    if (this.holders.has(name)) {
      const queue = this.queues.get(name) ?? [];
      queue.push(grant);
      this.queues.set(name, queue);
    } else grant.run();
  }

  request<T>(
    owner: string,
    name: string,
    options: { ifAvailable?: true; signal?: AbortSignal },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const grant: Grant = {
        owner,
        run: () => {
          const released = Promise.withResolvers<void>();
          // A killed owner's lock passes on, but nothing of the dead page or worker hears its end.
          let killed = false;
          this.holders.set(name, {
            owner,
            release: () => {
              killed = true;
              released.resolve();
            },
          });
          const end = (settle: () => void) => {
            if (this.holders.get(name)?.owner === owner) this.holders.delete(name);
            const hand = () => {
              const next = this.queues.get(name)?.shift();
              if (next !== undefined) this.tasks.later(() => next.run());
            };
            const unheard = [...this.unheard.keys()].find((held) => name.includes(held));
            if (unheard === undefined) hand();
            else this.unheard.get(unheard)?.push(hand);
            if (!killed) settle();
          };
          void Promise.race([Promise.resolve({}).then(callback), released.promise]).then(
            (value) => end(() => resolve(value as T)),
            (error: unknown) => end(() => reject(error)),
          );
        },
      };
      if (options.ifAvailable === true && this.holders.has(name)) {
        Promise.resolve(callback(null)).then(resolve, reject);
        return;
      }
      options.signal?.addEventListener("abort", () => {
        const queue = this.queues.get(name);
        const at = queue?.indexOf(grant) ?? -1;
        if (at >= 0) queue?.splice(at, 1);
        reject(options.signal?.reason);
      });
      const prefix = [...this.stalled.keys()].find((held) => name.includes(held));
      const stall = prefix === undefined ? undefined : this.stalled.get(prefix);
      if (stall !== undefined && (stall.owner === undefined || stall.owner === owner))
        stall.waiting.push(() => this.enter(name, grant));
      else this.tasks.later(() => this.enter(name, grant));
    });
  }

  stall(prefix: string, owner?: string): void {
    this.stalled.set(prefix, { owner, waiting: [] });
  }

  let(prefix: string): void {
    const waiting = this.stalled.get(prefix)?.waiting ?? [];
    this.stalled.delete(prefix);
    for (const enter of waiting) enter();
  }

  mute(part: string): void {
    this.unheard.set(part, []);
  }

  hear(part: string): void {
    const waiting = this.unheard.get(part) ?? [];
    this.unheard.delete(part);
    for (const hand of waiting) hand();
  }

  holding(owner: string): boolean {
    for (const holder of this.holders.values()) if (holder.owner === owner) return true;
    return false;
  }

  kill(owner: string): void {
    for (const holder of this.holders.values()) if (holder.owner === owner) holder.release();
    for (const queue of this.queues.values())
      for (let at = queue.length - 1; at >= 0; at -= 1)
        if (queue[at]?.owner === owner) queue.splice(at, 1);
  }

  worker(owner: string): LockManagerLike {
    return {
      request: (name, options, callback) => this.request(owner, name, options, () => callback()),
    };
  }

  page(owner: string): PageLockManager {
    return { request: (name, options, callback) => this.request(owner, name, options, callback) };
  }
}

interface Kept {
  readonly owner: string;
  readonly answer: string;
}

class Disk {
  readonly applied = new Map<string, number>();
  readonly receipts = new Map<string, Kept>();
  readonly sourced = new Set<string>();
  unsourced = 0;
  fence = 0;
  held = 0;
  budget = Number.POSITIVE_INFINITY;
  /** What a core's close awaits before its files close. */
  closes: Promise<void> = Promise.resolve();
  /** Workers that ended themselves while a core of theirs still held the store's files open. */
  unclosed = 0;
  readonly cores = new Set<Core>();

  flow(budget = Number.POSITIVE_INFINITY): void {
    this.budget = budget;
    for (const core of this.cores) core.pump();
  }
}

class Core {
  private dead = false;
  private readonly queue: Array<() => boolean> = [];
  private attend: ((client: string) => void) | undefined;
  private readonly unattended: string[] = [];
  /** Each client as the core keeps it, with its newest attached worker's generation (Superseded). */
  private readonly clients = new Map<
    string,
    { attended: boolean; ended: boolean; generation: number }
  >();
  private readonly replays = new Set<string>();
  private readonly running = new Map<string, Promise<string>>();
  private providers = 0;
  private readonly sources = new Set<number>();
  readonly runtime: Worker;

  constructor(
    private readonly disk: Disk,
    private readonly tasks: Tasks,
  ) {
    disk.cores.add(this);
    const runtime: Worker = Object.create(Worker.prototype);
    Object.assign(runtime, {
      pages: new Signal<WorkerPage | undefined>(undefined),
      trace: new Trace("walker"),
      state: "open",
      abandon: () => this.die(),
      drop: () => this.die(),
      supervise: () => undefined,
      close: async () => {
        await disk.closes;
        this.die();
      },
      remote: { adopt: () => true, ensure: async () => undefined, frame: undefined },
      store: {
        scope: {
          fence: {
            write: async () => {
              disk.fence += 1;
              for (const { owner } of disk.receipts.values()) this.attending(owner);
              return String(disk.fence);
            },
          },
          attach: (worker: string, attach: Attach) => this.attach(worker, attach),
          ack: (owner: string, ids: readonly string[]) => this.ack(owner, ids),
          keep: (owner: string, ids: readonly string[]) => this.keep(owner, ids),
          gone: () => undefined,
          ended: (client: string) => this.ended(client),
          heard: () => undefined,
          attended: (listener: (client: string) => void) => {
            this.attend = listener;
            for (const client of this.unattended.splice(0)) listener(client);
            return () => undefined;
          },
          deposed: () => () => undefined,
        },
        identity: {
          set: async (provider: number, source?: { token(force: boolean): Promise<unknown> }) => {
            this.sources.add(provider);
            source?.token(false).catch(() => undefined);
          },
          held: () => () => undefined,
        },
      },
      runner: {
        local: { ready: Promise.resolve(), configured: false },
        identity: { read: async () => ({ identity: null, identityKey: "signed-out" }) },
        mutation: (_: string, args: { write: string }, options: Record<string, unknown>) =>
          this.mutation(args.write, options),
      },
    });
    this.runtime = runtime;
  }

  die(): void {
    this.dead = true;
    this.queue.length = 0;
    this.disk.cores.delete(this);
  }

  private attending(client: string): void {
    const entry = this.clients.get(client) ?? { attended: false, ended: false, generation: 0 };
    this.clients.set(client, entry);
    if (entry.attended) return;
    entry.attended = true;
    if (this.attend === undefined) this.unattended.push(client);
    else this.attend(client);
  }

  private attach(_worker: string, attach: Attach) {
    const known = this.clients.get(attach.client);
    if (known !== undefined && known.generation > attach.generation)
      return new Promise<never>((_, reject) =>
        this.tasks.later(() =>
          reject(
            new EmbeddedError(
              "EMBEDDED_RUNTIME",
              "A newer worker of this ConvexEmbeddedClient already attached.",
            ),
          ),
        ),
      );
    const entry = known ?? { attended: false, ended: false, generation: 0 };
    entry.generation = attach.generation;
    this.clients.set(attach.client, entry);
    if (attach.carries) this.attending(attach.client);
    const fates = attach.carried.map(({ kind, sent, mutationId }) => {
      if (kind === "reset" && attach.reset) return "done" as const;
      if (kind !== "mutation" || !sent) return "run" as const;
      if (mutationId === undefined) return "indeterminate" as const;
      this.replays.add(mutationId);
      return "receipt" as const;
    });
    const answer = { provider: ++this.providers, fates };
    return new Promise<typeof answer>((resolve) => this.tasks.later(() => resolve(answer)));
  }

  private ack(owner: string, ids: readonly string[]): void {
    if (this.dead) return;
    for (const id of ids)
      if (this.disk.receipts.get(id)?.owner === owner) this.disk.receipts.delete(id);
  }

  private keep(owner: string, ids: readonly string[]): void {
    if (this.dead) return;
    const kept = new Set(ids);
    for (const [id, receipt] of this.disk.receipts)
      if (receipt.owner === owner && !kept.has(id)) this.disk.receipts.delete(id);
  }

  private ended(client: string): void {
    if (this.dead) return;
    const entry = this.clients.get(client);
    if (entry !== undefined) {
      entry.ended = true;
      entry.generation = 0;
    }
    for (const [id, receipt] of this.disk.receipts)
      if (receipt.owner === client) this.disk.receipts.delete(id);
  }

  private mutation(write: string, options: Record<string, unknown>): Promise<string> {
    const id = typeof options.mutationId === "string" ? options.mutationId : undefined;
    const owner = typeof options.receipt === "string" ? options.receipt : undefined;
    const provider = typeof options.provider === "number" ? options.provider : 0;
    if (owner !== undefined && this.disk.sourced.has(owner) && !this.sources.has(provider))
      this.disk.unsourced += 1;
    const replay = id !== undefined && this.replays.delete(id);
    const original = replay ? this.running.get(id) : undefined;
    if (original !== undefined) {
      this.tasks.later(() => this.pump());
      return original;
    }
    const answered = new Promise<string>((resolve) => {
      this.queue.push(() => {
        const receipt = replay ? this.disk.receipts.get(id) : undefined;
        if (receipt !== undefined) {
          this.tasks.later(() => resolve(receipt.answer));
          return true;
        }
        if (this.disk.budget <= 0) return false;
        this.disk.budget -= 1;
        this.disk.applied.set(write, (this.disk.applied.get(write) ?? 0) + 1);
        const answer = `answer:${write}`;
        const keeps = owner !== undefined && this.clients.get(owner)?.ended !== true;
        if (id !== undefined && keeps) this.disk.receipts.set(id, { owner, answer });
        if (id !== undefined) this.running.delete(id);
        this.tasks.later(() => resolve(answer));
        return true;
      });
      this.tasks.later(() => this.pump());
    });
    if (id !== undefined) this.running.set(id, answered);
    return answered;
  }

  pump(): void {
    while (!this.dead && this.queue[0]?.() === true) this.queue.shift();
  }
}

class Thread {
  id = "";
  private coordinator: Coordinator | undefined;
  private core: Core | undefined;
  private readonly message = new Set<(event: { data: WorkerResponse }) => void>();
  private inbox: WorkerRequest[] | undefined;
  private outbox: WorkerResponse[] | undefined;
  private ended = false;
  /** A carrier's worker, which no page's generation counts (docs/spec/runtime/tabs.yaml, Carried). */
  carries = false;

  constructor(
    private readonly world: World,
    private readonly build = SAME,
  ) {}

  get alive(): boolean {
    return !this.ended;
  }

  addEventListener(type: string, callback: (event: never) => void): void {
    if (type === "message") this.message.add(callback as (event: { data: WorkerResponse }) => void);
  }

  removeEventListener(type: string, callback: (event: never) => void): void {
    if (type === "message")
      this.message.delete(callback as (event: { data: WorkerResponse }) => void);
  }

  close(): void {}

  terminate(): void {
    this.kill();
  }

  kill(): void {
    this.ended = true;
    this.core?.die();
    this.world.channels.kill(this.id);
    this.world.locks.kill(this.id);
  }

  postMessage(message: WorkerRequest): void {
    const frame = structuredClone(message);
    if (this.inbox !== undefined) this.inbox.push(frame);
    else this.world.tasks.later(() => this.take(frame));
  }

  freeze(): void {
    this.inbox = [];
  }

  thaw(): void {
    const frames = this.inbox ?? [];
    this.inbox = undefined;
    for (const frame of frames) this.world.tasks.later(() => this.take(frame));
  }

  mute(): void {
    this.outbox = [];
  }

  flow(): void {
    const frames = this.outbox ?? [];
    this.outbox = undefined;
    for (const frame of frames) this.deliver(frame);
  }

  private deliver(frame: WorkerResponse): void {
    for (const listener of this.message) listener({ data: frame });
  }

  private take(frame: WorkerRequest): void {
    if (this.ended) return;
    if (frame.op === "init") return this.boot(frame);
    if (this.coordinator === undefined) {
      if (frame.op === "depart") this.kill();
      return;
    }
    this.coordinator.handle(frame);
  }

  private boot(init: InitRequest): void {
    this.id = init.runnerId;
    this.carries = init.generation === Carrier.GENERATION;
    this.world.threads.set(this.id, this);
    const global = {
      close: () => {
        if (this.core !== undefined && this.world.disk.cores.has(this.core))
          this.world.disk.unclosed += 1;
        this.kill();
      },
      postMessage: (response: WorkerResponse) => {
        if (this.ended && response.op !== "result") return;
        const frame = structuredClone(response);
        this.world.tasks.later(() => {
          if (this.outbox !== undefined) this.outbox.push(frame);
          else this.deliver(frame);
        });
      },
    };
    this.coordinator = new Coordinator(
      init,
      this.build.bundle,
      global,
      this.world.locks.worker(this.id),
      { open: (name) => this.world.channels.handle(name, this.id, this.build) },
      async () => {
        if (this.world.disk.held > 0) {
          this.world.disk.held -= 1;
          throw new StoreHeldError();
        }
        this.core = new Core(this.world.disk, this.world.tasks);
        return this.core.runtime;
      },
      async () => this.world.erasing,
    );
    void this.coordinator.start();
  }
}

/**
 * A following page's coordinator: the product's own `Inline`, run in its page
 * (docs/spec/runtime/tabs.yaml, Leader), its locks and channels owned by its runner id so a test
 * can hold or kill this generation's alone, as a worker's are.
 */
class Follower {
  id = "";
  carries = false;
  private killed = false;
  private readonly inline: Inline;
  private readonly listeners = new Map<
    (event: { data: WorkerResponse }) => void,
    (event: { data: WorkerResponse }) => void
  >();
  private inbox: WorkerRequest[] | undefined;
  private outbox: Array<() => void> | undefined;

  constructor(
    private readonly world: World,
    build = SAME,
  ) {
    this.inline = new Inline(
      build.bundle,
      {
        request: (name, options, callback) =>
          world.locks.request(this.id, name, options, () => callback()),
      },
      { open: (name) => world.channels.handle(name, this.id, build) },
    );
  }

  /** A coordinator holds its own lock until it ends. */
  get alive(): boolean {
    return !this.killed && this.world.locks.holding(this.id);
  }

  addEventListener(type: string, callback: (event: never) => void): void {
    if (type !== "message") return;
    const listener = callback as (event: { data: WorkerResponse }) => void;
    const wrapped = (event: { data: WorkerResponse }) => {
      if (this.killed) return;
      if (this.outbox !== undefined) this.outbox.push(() => listener(event));
      else listener(event);
    };
    this.listeners.set(listener, wrapped);
    this.inline.addEventListener("message", wrapped);
  }

  removeEventListener(type: string, callback: (event: never) => void): void {
    if (type !== "message") return;
    const listener = callback as (event: { data: WorkerResponse }) => void;
    const wrapped = this.listeners.get(listener);
    if (wrapped === undefined) return;
    this.listeners.delete(listener);
    this.inline.removeEventListener("message", wrapped);
  }

  start(): void {
    this.inline.start();
  }

  terminate(): void {
    this.inline.terminate();
  }

  /** Its page died: nothing more of it is heard, and its locks pass on. */
  kill(): void {
    this.killed = true;
    this.world.channels.kill(this.id);
    this.world.locks.kill(this.id);
  }

  postMessage(message: WorkerRequest): void {
    if (this.killed) return;
    if (message.op === "init") {
      this.id = message.runnerId;
      this.carries = message.generation === Carrier.GENERATION;
    }
    if (this.inbox !== undefined) this.inbox.push(message);
    else this.inline.postMessage(message);
  }

  freeze(): void {
    this.inbox = [];
  }

  thaw(): void {
    const frames = this.inbox ?? [];
    this.inbox = undefined;
    for (const frame of frames) this.inline.postMessage(frame);
  }

  mute(): void {
    this.outbox = [];
  }

  flow(): void {
    const frames = this.outbox ?? [];
    this.outbox = undefined;
    for (const frame of frames) frame();
  }
}

interface Write {
  readonly name: string;
  outcome: "unanswered" | "answered" | "indeterminate" | "refused";
}

class Tab {
  readonly threads: Array<Thread | Follower> = [];
  readonly writes: Write[] = [];
  readonly runner: WorkerRunner;
  readonly client: EmbeddedClient;
  private readonly listeners = new Map<string, () => void>();
  readonly opened: Promise<void>;
  private readonly owner: string;
  private warn: ((event: { preventDefault(): void }) => void) | undefined;
  closed = false;

  constructor(
    private readonly world: World,
    readonly name: string,
    stalled = false,
    build = SAME,
  ) {
    this.owner = `page:${name}`;
    if (stalled) world.locks.stall("client", this.owner);
    this.runner = new WorkerRunner({ bundle: build.bundle, functions: FUNCTIONS });
    const { channels } = world;
    const { owner } = this;
    const global: BrowserGlobal = {
      BroadcastChannel: class extends Handle {
        constructor(name: string) {
          super(channels, name, owner, build);
          channels.adopt(this);
        }
      },
      addEventListener: (type, callback) => this.listeners.set(type, callback),
      removeEventListener: (type) => this.listeners.delete(type),
      document: { visibilityState: "visible" },
      navigator: { locks: world.locks.page(this.owner), onLine: true },
    };
    Reflect.set(this.runner, "global", global);
    Reflect.set(this.runner, "worker", () => this.adopt(new Thread(world, build)));
    Reflect.set(this.runner, "inline", () => this.adopt(new Follower(world, build)));
    Reflect.set(globalThis, "window", {
      addEventListener: (_: string, warn: (event: { preventDefault(): void }) => void) => {
        this.warn = warn;
      },
      removeEventListener: () => undefined,
    });
    this.client = new EmbeddedClient({ runner: this.runner });
    Reflect.deleteProperty(globalThis, "window");
    this.opened = this.client.open();
  }

  private adopt<T extends Thread | Follower>(thread: T): T {
    this.threads.push(thread);
    return thread;
  }

  warned(): boolean {
    let warned = false;
    this.warn?.({
      preventDefault: () => {
        warned = true;
      },
    });
    return warned;
  }

  async leave(): Promise<void> {
    if (!this.warned())
      this.world.left.unwarned += this.writes.filter(
        ({ outcome }) => outcome === "unanswered",
      ).length;
    this.fire("pagehide");
    await this.world.tasks.quiet();
    this.world.locks.kill(this.owner);
    for (const thread of this.threads) thread.kill();
  }

  reset(): Promise<void> {
    return this.client.reset();
  }

  /** Sets a token source; an opaque token, no JWT, runs signed out as the deployment refuses it. */
  async sign(token: string | null = null): Promise<void> {
    if (token === null) this.world.disk.sourced.add(String(Reflect.get(this.runner, "client")));
    await this.runner.identity.set({ token: async () => token, change: () => undefined });
  }

  /** Sets a token source whose token resolves from `token`. */
  signWith(token: Promise<string | null>): Promise<void> {
    return this.runner.identity.set({ token: () => token, change: () => undefined });
  }

  get thread(): Thread | Follower {
    const thread = this.threads.at(-1);
    if (thread === undefined) throw new IndeterminateMutationError("the tab has no worker");
    return thread;
  }

  post(count: number): void {
    const start = this.writes.length;
    for (let at = start; at < start + count; at += 1) {
      const write: Write = { name: `${this.name}:${at}`, outcome: "unanswered" };
      this.writes.push(write);
      this.runner.mutation(ADD, { write: write.name }).then(
        () => {
          write.outcome = "answered";
        },
        (error: unknown) => {
          write.outcome = error instanceof IndeterminateMutationError ? "indeterminate" : "refused";
        },
      );
    }
  }

  call(count: number): void {
    const start = this.writes.length;
    for (let at = start; at < start + count; at += 1) {
      const write: Write = { name: `${this.name}:${at}`, outcome: "unanswered" };
      this.writes.push(write);
      this.client.mutation(ADD, { write: write.name }).then(
        () => {
          write.outcome = "answered";
        },
        (error: unknown) => {
          write.outcome = error instanceof IndeterminateMutationError ? "indeterminate" : "refused";
        },
      );
    }
  }

  fire(type: string): void {
    this.listeners.get(type)?.();
  }

  die(): void {
    for (const thread of this.threads) thread.kill();
    this.world.locks.kill(this.owner);
    this.writes.length = 0;
  }
}

/** The origin's localStorage, which every tab of the world shares, as the stage reads it. */
class Origin {
  private readonly items = new Map<string, string>();
  private keys: string[] | undefined;
  quota = Number.POSITIVE_INFINITY;

  get length(): number {
    return this.items.size;
  }

  get used(): number {
    let total = 0;
    for (const [key, value] of this.items) total += (key.length + value.length) * 2;
    return total;
  }

  getItem(key: string): string | null {
    return this.items.get(key) ?? null;
  }

  key(index: number): string | null {
    this.keys ??= [...this.items.keys()];
    return this.keys[index] ?? null;
  }

  removeItem(key: string): void {
    if (this.items.delete(key)) this.keys = undefined;
  }

  setItem(key: string, value: string): void {
    const prev = this.items.get(key);
    const delta =
      (key.length + value.length) * 2 - (prev === undefined ? 0 : (key.length + prev.length) * 2);
    if (this.used + delta > this.quota)
      throw new EmbeddedError("EMBEDDED_RUNTIME", "QuotaExceededError");
    if (prev === undefined) this.keys = undefined;
    this.items.set(key, value);
  }

  /** The frames no stamp of their client and epoch names (docs/spec/storage/stage.yaml, Stamped). */
  get unstamped(): number {
    let unstamped = 0;
    for (const [key, value] of this.items) {
      const at = key.indexOf(":stage:");
      if (at < 0 || key.includes(":identity:")) continue;
      const prefix = key.slice(0, key.indexOf(":", at + ":stage:".length) + 1);
      const name = key.slice(prefix.length);
      const epoch = Reflect.get(JSON.parse(value), "epoch");
      if (!this.items.has(`${prefix}identity:${name.slice(0, name.lastIndexOf(":"))}:${epoch}`))
        unstamped += 1;
    }
    return unstamped;
  }
}

class World {
  readonly tasks = new Tasks();
  readonly channels = new Channels(this.tasks);
  readonly locks = new Locks(this.tasks);
  readonly disk = new Disk();
  readonly origin = new Origin();
  readonly threads = new Map<string, Thread>();
  erasing: Promise<void> = Promise.resolve();
  readonly tabs: Tab[] = [];
  readonly left = { unwarned: 0 };

  constructor() {
    Object.defineProperty(globalThis, "localStorage", { configurable: true, value: this.origin });
    Object.defineProperty(navigator, "storage", {
      configurable: true,
      value: {
        getDirectory: async () => ({
          removeEntry: async () => this.disk.receipts.clear(),
          keys: async function* () {},
        }),
      },
    });
  }

  async tab(name: string): Promise<Tab> {
    const tab = new Tab(this, name);
    this.tabs.push(tab);
    await tab.opened;
    await this.tasks.quiet();
    return tab;
  }

  async tally(): Promise<Counted> {
    await this.tasks.quiet();
    const waiting = this.disk.receipts.size;
    for (const tab of this.tabs) tab.runner.trace.subscribe(() => undefined)();
    await this.tasks.quiet();
    const counted: Counted = {
      waiting,
      written: this.tabs.reduce((written, tab) => written + tab.writes.length, 0),
      lost: 0,
      twice: 0,
      unanswered: 0,
      indeterminate: 0,
      receipts: 0,
      unwarned: this.left.unwarned,
      unsourced: this.disk.unsourced,
      lingering: 0,
      unstamped: this.origin.unstamped,
      unclosed: this.disk.unclosed,
    };
    for (const tab of this.tabs) {
      for (const write of tab.writes) {
        const applied = this.disk.applied.get(write.name) ?? 0;
        if (applied > 1) counted.twice += 1;
        if (applied === 0) counted.lost += 1;
        if (write.outcome === "unanswered") counted.unanswered += 1;
        if (write.outcome === "indeterminate") counted.indeterminate += 1;
      }
    }
    counted.receipts = this.disk.receipts.size;
    for (const tab of this.tabs) {
      const generations = tab.threads.filter(({ carries }) => !carries);
      counted.lingering += generations.filter(
        (thread, at) => thread.alive && (tab.closed || at < generations.length - 1),
      ).length;
      counted.lingering += tab.threads.filter(({ carries, alive }) => carries && alive).length;
    }
    return counted;
  }
}

interface Counted {
  /**
   * {@link Receipt}: the receipts on the store before each live page posts its next frame (a span
   * observer joins), which carries the answers it took; `receipts` counts what stays after it.
   */
  waiting: number;
  written: number;
  lost: number;
  twice: number;
  unanswered: number;
  indeterminate: number;
  receipts: number;
  unwarned: number;
  unsourced: number;
  lingering: number;
  unstamped: number;
  /** {@link Leave}: workers that ended before their store's files closed. */
  unclosed: number;
}

const suspend = (tab: Tab): void => tab.fire("pagehide");
const resume = (tab: Tab): void => tab.fire("pageshow");

type Scenario = (n: number) => Promise<Counted>;

const GATED = [
  "lost",
  "twice",
  "unanswered",
  "indeterminate",
  "receipts",
  "unwarned",
  "unsourced",
  "lingering",
  "unstamped",
  "unclosed",
] as const;

async function carried(tabs: number, n: number, committed: number, unseen: boolean) {
  const world = new World();
  const tab = await world.tab("a");
  const page = tabs === 1 ? tab : await world.tab("b");
  world.disk.budget = committed;
  if (unseen) page.thread.mute();
  page.post(n);
  await world.tasks.quiet();
  suspend(page);
  await world.tasks.quiet();
  world.disk.budget = Number.POSITIVE_INFINITY;
  resume(page);
  return world;
}

const BEARER = (() => {
  const payload = Buffer.from(
    JSON.stringify({
      iss: "https://issuer.example.test/tenant/stamp-quota-check",
      sub: `subject-${"0123456789".repeat(20)}`,
    }),
  ).toString("base64url");
  return `eyJhbGciOiJub25lIn0.${payload}.sig`;
})();

function stageLimitRefused(error: unknown): boolean {
  return (
    error instanceof EmbeddedInadmissibleError &&
    error.refusal === "limitExceeded" &&
    error.message.includes("stageBytes")
  );
}

/** {@link Stranded} */
const STRANDED = {
  "a leader page whose stamp hit quota carries once space frees": async (n: number) => {
    const world = new World();
    const page = await world.tab("a");
    const carrier = await world.tab("b");
    await carrier.sign(BEARER);
    await world.tasks.quiet();
    world.origin.quota = world.origin.used;
    await page.sign(BEARER);
    await world.tasks.quiet();
    world.origin.quota = Number.POSITIVE_INFINITY;
    world.disk.budget = 0;
    page.call(n);
    await world.tasks.quiet();
    const unstamped = world.origin.unstamped;
    await page.leave();
    world.disk.flow();
    const counted = await world.tally();
    return { ...counted, unstamped: counted.unstamped + unstamped + counted.lost };
  },
  "a leader page closes with its writes unrun": async (n: number) => {
    const world = new World();
    const page = await world.tab("a");
    await world.tab("b");
    world.disk.budget = 0;
    page.call(n);
    await world.tasks.quiet();
    await page.leave();
    world.disk.flow();
    return world.tally();
  },
  "a follower page closes with its writes reaching the leader": async (n: number) => {
    const world = new World();
    await world.tab("a");
    const page = await world.tab("b");
    world.disk.budget = 0;
    page.call(n);
    await world.tasks.quiet();
    await page.leave();
    world.disk.flow();
    return world.tally();
  },
  "a leader page signed in with an opaque token closes with its writes unrun": async (
    n: number,
  ) => {
    const world = new World();
    const page = await world.tab("a");
    await world.tab("b");
    await page.sign("opaque");
    await world.tasks.quiet();
    world.disk.budget = 0;
    page.call(n);
    await world.tasks.quiet();
    await page.leave();
    world.disk.flow();
    return world.tally();
  },
  "a follower dies, its lock's end heard before its frames": async (n: number) => {
    const world = new World();
    await world.tab("a");
    const page = await world.tab("b");
    const older = page.thread;
    world.channels.hold(older.id);
    page.call(n);
    await world.tasks.quiet();
    await page.leave();
    await world.tasks.quiet();
    world.channels.let(older.id);
    return world.tally();
  },
} as const;

const SCENARIOS: ReadonlyArray<readonly [string, Scenario]> = [
  ["own store: none committed", async (n) => (await carried(1, n, 0, false)).tally()],
  ["own store: half committed", async (n) => (await carried(1, n, n >> 1, false)).tally()],
  ["own store: all committed, answers unseen", async (n) => (await carried(1, n, n, true)).tally()],
  ["another tab's store: none committed", async (n) => (await carried(2, n, 0, false)).tally()],
  [
    "another tab's store: half committed",
    async (n) => (await carried(2, n, n >> 1, false)).tally(),
  ],
  [
    "another tab's store: all committed, answers unseen",
    async (n) => (await carried(2, n, n, true)).tally(),
  ],
  [
    "suspended twice before an answer",
    async (n) => {
      const world = await carried(2, n, n >> 1, true);
      await world.tasks.quiet();
      const page = world.tabs[1];
      if (page === undefined) throw new StoreHeldError();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      return world.tally();
    },
  ],
  [
    "a late frame of the older worker after the replay's answer",
    async (n) => {
      const world = new World();
      await world.tab("a");
      const page = await world.tab("b");
      const older = page.thread;
      world.channels.hold(older.id);
      world.locks.mute(older.id);
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      await world.tasks.quiet();
      world.channels.let(older.id);
      await world.tasks.quiet();
      world.locks.hear(older.id);
      return world.tally();
    },
  ],
  [
    "the leader dies before the newer worker attaches",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      await world.tab("b");
      const page = await world.tab("c");
      world.disk.budget = n >> 1;
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      leader.die();
      await world.tasks.quiet();
      world.disk.budget = Number.POSITIVE_INFINITY;
      resume(page);
      return world.tally();
    },
  ],
  [
    "the leader dies with the replays half run",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      await world.tab("b");
      const page = await world.tab("c");
      world.disk.budget = n >> 2;
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      world.disk.budget = n >> 2;
      resume(page);
      await world.tasks.quiet();
      leader.die();
      await world.tasks.quiet();
      world.disk.budget = Number.POSITIVE_INFINITY;
      world.disk.flow();
      return world.tally();
    },
  ],
  [
    "the leader dies with the replays' answers unseen",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      await world.tab("b");
      const page = await world.tab("c");
      world.disk.budget = 0;
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      world.disk.budget = Number.POSITIVE_INFINITY;
      resume(page);
      await world.tasks.quiet();
      page.thread.mute();
      world.disk.flow();
      await world.tasks.quiet();
      leader.die();
      return world.tally();
    },
  ],
  [
    "a worker that never departed attaches to the next term first",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      await world.tab("b");
      const page = await world.tab("c");
      const older = page.thread;
      older.freeze();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      await world.tasks.quiet();
      const newer = page.thread;
      newer.mute();
      page.post(n);
      await world.tasks.quiet();
      world.channels.hold(newer.id);
      leader.die();
      await world.tasks.quiet();
      world.channels.let(newer.id);
      await world.tasks.quiet();
      newer.flow();
      older.thaw();
      return world.tally();
    },
  ],
  [
    "a worker that never departed attaches to the next term last",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      await world.tab("b");
      const page = await world.tab("c");
      const older = page.thread;
      older.freeze();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      await world.tasks.quiet();
      const newer = page.thread;
      newer.mute();
      page.post(n);
      await world.tasks.quiet();
      world.channels.hold(older.id);
      leader.die();
      await world.tasks.quiet();
      world.channels.let(older.id);
      await world.tasks.quiet();
      newer.flow();
      older.thaw();
      return world.tally();
    },
  ],
  [
    "the store is still held when the page resumes",
    async (n) => {
      const world = new World();
      const page = await world.tab("a");
      world.disk.budget = n >> 1;
      page.post(n);
      await world.tasks.quiet();
      world.disk.held = 1;
      suspend(page);
      await world.tasks.quiet();
      world.disk.budget = Number.POSITIVE_INFINITY;
      resume(page);
      await world.tasks.quiet();
      page.fire("focus");
      return world.tally();
    },
  ],
  [
    "the leader dies with its files held and the client's question unanswered",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      world.channels.hold(leader.thread.id);
      page.call(n);
      await world.tasks.quiet();
      world.disk.held = 1;
      leader.die();
      await world.tasks.quiet();
      page.fire("focus");
      return world.tally();
    },
  ],
  [
    "a write called while the files stay held",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      world.disk.held = 2;
      leader.die();
      await world.tasks.quiet();
      page.call(n);
      await world.tasks.quiet();
      page.fire("focus");
      return world.tally();
    },
  ],
  [
    "the page's client lock is granted after its leader asks for it",
    async (n) => {
      const world = new World();
      await world.tab("a");
      const page = new Tab(world, "b", true);
      world.tabs.push(page);
      await world.tasks.quiet();
      world.locks.let("client");
      await page.opened;
      await world.tasks.quiet();
      page.thread.mute();
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      return world.tally();
    },
  ],
  [
    "the client closes with its writes carried",
    async (n) => {
      const world = new World();
      const page = await world.tab("a");
      world.disk.budget = 0;
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      await page.runner.close().catch(() => undefined);
      const counted = await world.tally();
      return { ...counted, lost: 0, indeterminate: 0 };
    },
  ],
  [
    "the client closes with its writes waiting on held files",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      world.channels.hold(leader.thread.id);
      page.call(n);
      await world.tasks.quiet();
      world.disk.held = 1;
      leader.die();
      await world.tasks.quiet();
      void page.client.close().catch(() => undefined);
      await world.tasks.quiet();
      await world.tab("c");
      const counted = await world.tally();
      return { ...counted, lost: 0, indeterminate: 0 };
    },
  ],
  [
    "the client closes and then its leader dies with the files held",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      world.channels.hold(leader.thread.id);
      page.call(n);
      await world.tasks.quiet();
      void page.client.close().catch(() => undefined);
      await world.tasks.quiet();
      world.disk.held = 1;
      leader.die();
      await world.tasks.quiet();
      await world.tab("c");
      const counted = await world.tally();
      return { ...counted, lost: 0, indeterminate: 0 };
    },
  ],
  [
    "the client closes while its client lock is not granted",
    async (n) => {
      const world = new World();
      await world.tab("a");
      const page = new Tab(world, "b", true);
      world.tabs.push(page);
      await world.tasks.quiet();
      let waiting = n + 2;
      const closed = (error: unknown): void => {
        if (error instanceof EmbeddedClosedError) waiting -= 1;
      };
      page.opened.catch(closed);
      for (let at = 0; at < n; at += 1)
        page.client.mutation(ADD, { write: `b:${at}` }).catch(closed);
      void page.client.close().then(() => {
        waiting -= 1;
      });
      const counted = await world.tally();
      return { ...counted, unanswered: counted.unanswered + waiting };
    },
  ],
  [
    "the files held, another tab takes the store, and the page stays idle",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      await world.tab("c");
      world.channels.hold(leader.thread.id);
      page.call(n);
      await world.tasks.quiet();
      world.disk.held = 1;
      leader.die();
      return world.tally();
    },
  ],
  [
    "a page's lock's end heard before its older worker's frames, the page alive",
    async (n) => {
      const world = new World();
      await world.tab("a");
      const page = await world.tab("b");
      const older = page.thread;
      world.channels.hold(older.id);
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      await world.tasks.quiet();
      world.channels.let(older.id);
      return world.tally();
    },
  ],
  [
    "a resumed page's writes run under the source it set",
    async (n) => {
      const world = new World();
      await world.tab("a");
      const page = await world.tab("b");
      await page.sign();
      await world.tasks.quiet();
      world.disk.budget = 0;
      page.post(n);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      world.disk.budget = Number.POSITIVE_INFINITY;
      resume(page);
      return world.tally();
    },
  ],
  [
    "the leader dies and a follower's writes run under the source it set",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      await page.sign();
      await world.tasks.quiet();
      world.disk.budget = 0;
      page.post(n);
      await world.tasks.quiet();
      leader.die();
      await world.tasks.quiet();
      world.disk.flow();
      return world.tally();
    },
  ],
  [
    "the client resets with its writes on held files, its store open",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      world.channels.hold(leader.thread.id);
      page.call(n);
      await world.tasks.quiet();
      world.disk.held = 1;
      leader.die();
      await world.tasks.quiet();
      await page.reset();
      const counted = await world.tally();
      return { ...counted, lost: 0, indeterminate: 0 };
    },
  ],
  [
    "the client resets with its writes on held files, its reopen refused",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      world.channels.hold(leader.thread.id);
      page.call(n);
      await world.tasks.quiet();
      world.disk.held = 2;
      leader.die();
      await world.tasks.quiet();
      page.fire("focus");
      await world.tasks.quiet();
      await page.reset();
      const counted = await world.tally();
      return { ...counted, lost: 0, indeterminate: 0 };
    },
  ],
  [
    "a long-lived client, an acknowledgement lost to each of n leaders",
    async (n) => {
      const world = new World();
      let leader = await world.tab("l0");
      world.locks.stall("storage-owner", "page:page");
      const page = await world.tab("page");
      for (let round = 1; round <= n; round += 1) {
        const next = await world.tab(`l${round}`);
        page.thread.mute();
        page.post(1);
        await world.tasks.quiet();
        world.channels.hold(page.thread.id);
        page.thread.flow();
        await world.tasks.quiet();
        leader.die();
        await world.tasks.quiet();
        world.channels.let(page.thread.id);
        await world.tasks.quiet();
        leader = next;
      }
      return world.tally();
    },
  ],
  [
    "an older worker's attach arrives after a newer one attached and ended",
    async (n) => {
      const world = new World();
      const leader = await world.tab("a");
      world.locks.stall("storage-owner", "page:page");
      const page = await world.tab("page");
      await world.tab("c");
      // The worker the next page starts once it holds storage, whose id no test knows before.
      world.locks.stall(":store");
      leader.die();
      await world.tasks.quiet();
      page.post(n);
      await world.tasks.quiet();
      const older = page.thread;
      world.channels.hold(older.id);
      world.locks.let(":store");
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      world.channels.let(older.id);
      await world.tasks.quiet();
      resume(page);
      return world.tally();
    },
  ],
  [
    "a follower closes before its leader has heard it attach",
    async () => {
      const world = new World();
      await world.tab("a");
      world.channels.defer("door");
      const page = new Tab(world, "b");
      world.tabs.push(page);
      page.opened.catch(() => undefined);
      await world.tasks.quiet();
      suspend(page);
      page.closed = true;
      await world.tasks.quiet();
      world.channels.release();
      return world.tally();
    },
  ],
  [
    "a follower closes while its leader resets",
    async () => {
      const world = new World();
      const leader = await world.tab("a");
      const page = await world.tab("b");
      const erased = Promise.withResolvers<void>();
      world.erasing = erased.promise;
      void leader.reset().catch(() => undefined);
      await world.tasks.quiet();
      suspend(page);
      page.closed = true;
      await world.tasks.quiet();
      erased.resolve();
      return world.tally();
    },
  ],
  [
    "a leader page leaves while its store resets",
    async () => {
      const world = new World();
      const page = await world.tab("a");
      const closes = Promise.withResolvers<void>();
      world.disk.closes = closes.promise;
      void page.reset().catch(() => undefined);
      await world.tasks.quiet();
      suspend(page);
      page.closed = true;
      await world.tasks.quiet();
      closes.resolve();
      return world.tally();
    },
  ],
  [
    "a write called as its leader page resets",
    async (n) => {
      const world = new World();
      const page = await world.tab("a");
      void page.reset().catch(() => undefined);
      page.call(n);
      return world.tally();
    },
  ],
  [
    "a write called as its resumed page resets",
    async (n) => {
      const world = new World();
      const page = await world.tab("a");
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      void page.reset().catch(() => undefined);
      page.call(n);
      return world.tally();
    },
  ],
  [
    "a page dies with its receipts on the store",
    async (n) => {
      const world = new World();
      await world.tab("a");
      const page = await world.tab("b");
      page.thread.mute();
      page.post(n);
      await world.tasks.quiet();
      page.die();
      return world.tally();
    },
  ],
  [
    "a page whose stamp hit quota refuses while full and stamps once space frees",
    async (n) => {
      const world = new World();
      const page = await world.tab("a");
      await world.tab("b");
      world.origin.quota = world.origin.used;
      await page.sign(BEARER);
      await world.tasks.quiet();
      // Leave room for a small frame (~320 B) but not the larger bearer stamp (~680 B).
      world.origin.quota = world.origin.used + 450;
      world.disk.budget = 0;
      let refused = 0;
      for (let at = 0; at < n; at += 1) {
        void page.runner.mutation(ADD, { write: `r:${at}` }).then(
          () => undefined,
          (error: unknown) => {
            if (stageLimitRefused(error)) refused += 1;
          },
        );
      }
      await world.tasks.quiet();
      const wrong = n - refused;
      const unstamped = world.origin.unstamped;
      const posted = world.disk.receipts.size + world.disk.applied.size;
      world.origin.quota = Number.POSITIVE_INFINITY;
      page.post(n);
      await world.tasks.quiet();
      const unstampedAfter = world.origin.unstamped;
      suspend(page);
      await world.tasks.quiet();
      world.disk.flow();
      resume(page);
      const counted = await world.tally();
      return {
        ...counted,
        lost: counted.lost + wrong + posted,
        unstamped: counted.unstamped + unstamped + unstampedAfter,
      };
    },
  ],
  [
    "waiting writes are refused when their epoch's stamp hits quota",
    async (n) => {
      const world = new World();
      const page = await world.tab("a");
      await world.tab("b");
      const token = Promise.withResolvers<string | null>();
      const signed = page.signWith(token.promise);
      world.disk.budget = 0;
      let refused = 0;
      for (let at = 0; at < n; at += 1) {
        void page.runner.mutation(ADD, { write: `w:${at}` }).then(
          () => undefined,
          (error: unknown) => {
            if (stageLimitRefused(error)) refused += 1;
          },
        );
      }
      await world.tasks.quiet();
      // Leave room for a frame (~320 B) but not the bearer stamp (~680 B).
      world.origin.quota = world.origin.used + 450;
      token.resolve(BEARER);
      await signed;
      await world.tasks.quiet();
      const wrong = n - refused;
      const unstamped = world.origin.unstamped;
      world.origin.quota = Number.POSITIVE_INFINITY;
      world.disk.flow();
      await world.tasks.quiet();
      suspend(page);
      await world.tasks.quiet();
      resume(page);
      const counted = await world.tally();
      return {
        ...counted,
        lost: counted.lost + wrong,
        unstamped: counted.unstamped + unstamped,
      };
    },
  ],
];

export class CarryCost {
  /** {@link Stranded}: an offline page marks `networkOnline` before `spawn()` with no yield. */
  private static async offlineBoot(): Promise<number> {
    const origin = new Origin();
    Object.defineProperty(globalThis, "localStorage", { configurable: true, value: origin });
    Object.defineProperty(navigator, "storage", {
      configurable: true,
      value: { persist: async () => true },
    });
    const frames: WorkerRequest[] = [];
    const runner = new WorkerRunner({
      bundle: BUNDLE,
      functions: FUNCTIONS,
      remote: { url: "https://example.convex.cloud", convexClientHeader: "bench" },
    });
    const global: BrowserGlobal = {
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
      document: { visibilityState: "visible" },
      navigator: {
        onLine: false,
        locks: {
          request: async (_name, _opts, cb) => {
            await Promise.resolve();
            return cb({});
          },
        },
      },
    };
    Reflect.set(runner, "global", global);
    Reflect.set(runner, "program", () => Promise.resolve(undefined));
    Reflect.set(runner, "worker", () => {
      const listeners = new Set<(event: { data: WorkerResponse }) => void>();
      return {
        addEventListener: (type: string, cb: (event: { data: WorkerResponse }) => void) => {
          if (type === "message") listeners.add(cb);
        },
        removeEventListener: (type: string, cb: (event: { data: WorkerResponse }) => void) => {
          if (type === "message") listeners.delete(cb);
        },
        postMessage: (msg: WorkerRequest) => {
          frames.push(msg);
          if (msg.op === "init" || msg.op === "close") {
            for (const listener of listeners)
              listener({ data: { id: msg.id, op: "result", result: false } });
          }
        },
        terminate: () => undefined,
      };
    });
    const opened = runner.open();
    const syncOffline = Reflect.get(runner, "networkOnline") === false;
    await opened;
    const init = frames.find((frame) => frame.op === "init");
    const initOffline = init !== undefined && init.op === "init" && init.remote?.offline === true;
    const redundantNetwork = frames.some((frame) => frame.op === "network");
    await runner.close().catch(() => undefined);
    let failures = 0;
    if (!syncOffline) failures += 1;
    if (!initOffline) failures += 1;
    if (redundantNetwork) failures += 1;
    return failures;
  }

  /**
   * {@link Tabs}: a tab of another build than its leader's fails nothing; its writes wait, its
   * `protocol` says `tabs`, and once the leader's tab leaves it leads and every write applies once.
   */
  private static async apart(n: number): Promise<number> {
    const world = new World();
    const leader = await world.tab("a");
    const page = new Tab(world, "b", false, {
      bundle: new BundleIdentity("m-next", "s"),
      foreign: false,
    });
    world.tabs.push(page);
    const refused = page.opened.then(
      () => false,
      () => true,
    );
    await world.tasks.quiet();
    page.call(n);
    await world.tasks.quiet();
    let failures = page.writes.filter(({ outcome }) => outcome !== "unanswered").length;
    if (page.client.protocol() !== "tabs") failures += 1;
    await leader.leave();
    if (await refused) failures += 1;
    await world.tasks.quiet();
    for (const write of page.writes)
      if (write.outcome !== "answered" || world.disk.applied.get(write.name) !== 1) failures += 1;
    if (page.client.protocol() !== "current") failures += 1;
    return failures;
  }

  /**
   * {@link Tabs}: a tab of another coordination contract holds as a tab of another bundle does: the
   * leader answers its seek, so it says `tabs`; a later leader of a newer release moves it to
   * `update`; and once every other build's tab leaves it leads and every write applies once.
   */
  private static async foreign(n: number): Promise<number> {
    const world = new World();
    const leader = await world.tab("a");
    const newer = new Tab(world, "c", false, {
      bundle: BUNDLE,
      foreign: false,
      release: "999.0.0",
    });
    world.tabs.push(newer);
    await newer.opened;
    await world.tasks.quiet();
    const page = new Tab(world, "b", false, { bundle: BUNDLE, foreign: true });
    world.tabs.push(page);
    const refused = page.opened.then(
      () => false,
      () => true,
    );
    await world.tasks.quiet();
    page.call(n);
    await world.tasks.quiet();
    let failures = page.writes.filter(({ outcome }) => outcome !== "unanswered").length;
    if (page.client.protocol() !== "tabs") failures += 1;
    await leader.leave();
    await world.tasks.quiet();
    failures += page.writes.filter(({ outcome }) => outcome !== "unanswered").length;
    if (page.client.protocol() !== "update") failures += 1;
    await newer.leave();
    if (await refused) failures += 1;
    await world.tasks.quiet();
    for (const write of page.writes)
      if (write.outcome !== "answered" || world.disk.applied.get(write.name) !== 1) failures += 1;
    if (page.client.protocol() !== "current") failures += 1;
    return failures;
  }

  /**
   * {@link Tabs}: a tab held apart by its own contract's leader stays apart when that leader
   * answers another contract's seek, its `protocol` never reading `current` meanwhile and none of
   * its waiting writes sent, so once the leader's tab leaves it leads and applies each once.
   */
  private static async rebroadcast(n: number): Promise<number> {
    const world = new World();
    const leader = await world.tab("a");
    const page = new Tab(world, "b", false, {
      bundle: new BundleIdentity("m-next", "s"),
      foreign: false,
    });
    world.tabs.push(page);
    const refused = page.opened.then(
      () => false,
      () => true,
    );
    await world.tasks.quiet();
    const shown: string[] = [];
    const unsubscribe = page.client.subscribeToProtocol((protocol) => shown.push(protocol));
    page.call(n);
    await world.tasks.quiet();
    const other = new Tab(world, "c", false, { bundle: BUNDLE, foreign: true });
    world.tabs.push(other);
    void other.opened.catch(() => undefined);
    await world.tasks.quiet();
    unsubscribe();
    let failures = shown.filter((protocol) => protocol !== "tabs").length;
    await leader.leave();
    if (await refused) failures += 1;
    await world.tasks.quiet();
    for (const write of page.writes)
      if (write.outcome !== "answered" || world.disk.applied.get(write.name) !== 1) failures += 1;
    return failures;
  }

  /**
   * {@link Tabs}: a tab asked by a leader of its own build follows it though a late `lead` of
   * another contract's outgoing leader reaches it before the leader's `attached`.
   */
  private static async late(n: number): Promise<number> {
    const world = new World();
    const leader = await world.tab("a");
    world.channels.hold(leader.thread.id);
    const page = new Tab(world, "b", false);
    world.tabs.push(page);
    let opened = false;
    void page.opened.then(
      () => (opened = true),
      () => undefined,
    );
    await world.tasks.quiet();
    world.channels.let(leader.thread.id);
    world.channels.hold(leader.thread.id);
    await world.tasks.quiet();
    const control = world.channels.named(":control");
    if (control === undefined) return 1;
    world.channels.handle(control, "outgoing", { bundle: BUNDLE, foreign: true }).postMessage({
      coordinationId: CURRENT_BROWSER_COORDINATION_CONTRACT_ID,
      op: "lead",
      release: "0.0.0",
      term: { fence: "1", leaderId: "outgoing" },
    });
    await world.tasks.quiet();
    world.channels.let(leader.thread.id);
    await world.tasks.quiet();
    page.call(n);
    await world.tasks.quiet();
    let failures = opened ? 0 : 1;
    for (const write of page.writes)
      if (write.outcome !== "answered" || world.disk.applied.get(write.name) !== 1) failures += 1;
    if (page.client.protocol() !== "current") failures += 1;
    return failures;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 20;
    const lines: string[] = [];
    let held = true;
    for (const [name, scenario] of SCENARIOS) {
      const [small, large] = [await scenario(n), await scenario(10 * n)];
      for (const key of GATED) {
        const pass = small[key] === 0 && large[key] === 0;
        held &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "L4", gate: `carry ${name}: ${key}`, unit: "writes", n, m: 10 * n, at: small[key], atM: large[key], bound: "= 0", pass })}`,
        );
      }
      const pass = small.waiting <= small.written && large.waiting <= large.written;
      held &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "L4", gate: `carry ${name}: waiting`, unit: "writes", n, m: 10 * n, at: small.waiting, atM: large.waiting, bound: "<= written", pass })}`,
      );
    }
    for (const [name, scenario] of Object.entries(STRANDED)) {
      const [small, large] = [await scenario(n), await scenario(10 * n)];
      for (const key of GATED) {
        if (key === "lost" || key === "unanswered") continue;
        const pass = small[key] === 0 && large[key] === 0;
        held &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "L4", gate: `carry stranded: ${name}: ${key}`, unit: "writes", n, m: 10 * n, at: small[key], atM: large[key], bound: "= 0", pass })}`,
        );
      }
    }
    for (const [at, count] of [n, 10 * n].entries()) {
      const failures = await CarryCost.apart(count);
      const pass = failures === 0;
      held &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "L4", gate: `carry another build's tab holds, then leads (${at === 0 ? "n" : "m"})`, unit: "failures", n: count, m: count, at: failures, atM: failures, bound: "= 0", pass })}`,
      );
    }
    for (const [at, count] of [n, 10 * n].entries()) {
      const failures = await CarryCost.foreign(count);
      const pass = failures === 0;
      held &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "L4", gate: `carry another contract's tab holds, then leads (${at === 0 ? "n" : "m"})`, unit: "failures", n: count, m: count, at: failures, atM: failures, bound: "= 0", pass })}`,
      );
    }
    for (const [name, scenario] of [
      [
        "an apart tab stays apart when its leader answers another contract's seek",
        CarryCost.rebroadcast,
      ],
      ["an asked tab follows its leader past a late lead of another contract", CarryCost.late],
    ] as const)
      for (const [at, count] of [n, 10 * n].entries()) {
        const failures = await scenario(count);
        const pass = failures === 0;
        held &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "L4", gate: `carry ${name} (${at === 0 ? "n" : "m"})`, unit: "failures", n: count, m: count, at: failures, atM: failures, bound: "= 0", pass })}`,
        );
      }
    const offlineFailures = await CarryCost.offlineBoot();
    const offlinePass = offlineFailures === 0;
    held &&= offlinePass;
    lines.push(
      `gate ${JSON.stringify({ item: "L4", gate: "carry offline boot: networkOnline before spawn", unit: "failures", n: 1, m: 1, at: offlineFailures, atM: offlineFailures, bound: "= 0", pass: offlinePass })}`,
    );
    return { lines, flat: held };
  }
}
