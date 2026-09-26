import { vi } from "vitest";

import { BundleIdentity } from "../../../src/browser/identity";
import { Coordinator, type OpenRuntime } from "../../../src/browser/coordinator/runtime";
import {
  storageOwnerLockName,
  type BroadcastChannelLike,
  type Frame,
  type LockManagerLike,
} from "../../../src/browser/coordinator/protocol";
import type { EmbeddedWorker, WorkerRequest, WorkerResponse } from "../../../src/browser/protocol";
import { WorkerRunner, type BrowserGlobal, type PageLockManager } from "../../../src/browser/proxy";
import type { Worker } from "../../../src/browser/runtime";
import { withRemote } from "../runtime";

/**
 * A deterministic model of one origin's tabs: every page, every dedicated worker, the Web Locks
 * they share, and the BroadcastChannels between the workers, with the product's page runner and
 * worker coordinator running unchanged over them. Every cross-agent hop (a lock grant, a channel
 * frame, a page-to-worker message) is a timer the schedule places, so a test runs under fake
 * timers and decides what is delayed, held, reordered, or never delivered.
 */

/** One browsing agent: a page or a dedicated worker. Its death releases what it holds. */
export class Agent {
  alive = true;

  constructor(readonly name: string) {}
}

/** The delay, in simulated milliseconds, each hop takes; the default delivers each at once. */
export interface Schedule {
  /** A channel frame from `from` to `to`; `undefined` holds it until the test releases it. */
  frame(from: Agent, to: Agent, frame: Frame): number | undefined;
  /** A page-to-worker or worker-to-page message. */
  message(from: Agent, to: Agent): number;
  /** How long a terminated worker or a closed page keeps running before the browser stops it. */
  death(agent: Agent): number;
  /** How long a promoted worker takes to open the store. */
  open?(worker: Agent): number;
}

class Immediate implements Schedule {
  frame(): number {
    return 0;
  }

  message(): number {
    return 0;
  }

  death(): number {
    return 0;
  }
}

/** A seeded schedule: every hop is delayed by up to `spread` ms, FIFO per sender and receiver. */
export class Drawn implements Schedule {
  private state: number;
  private readonly last = new Map<string, number>();

  constructor(
    seed: number,
    private readonly spread: number,
    private readonly now: () => number,
  ) {
    this.state = seed >>> 0 || 1;
  }

  frame(from: Agent, to: Agent): number {
    return this.ordered(`${from.name}>${to.name}`);
  }

  message(from: Agent, to: Agent): number {
    return this.ordered(`${from.name}>${to.name}`);
  }

  death(): number {
    return Math.floor(this.next() * this.spread * 4);
  }

  open(): number {
    return Math.floor(this.next() * this.spread * 4);
  }

  next(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
  }

  private ordered(pair: string): number {
    const now = this.now();
    const at = Math.max(now + Math.floor(this.next() * this.spread), this.last.get(pair) ?? 0);
    this.last.set(pair, at);
    return at - now;
  }
}

interface Grant {
  agent: Agent;
  callback: (lock: object | null) => unknown;
  held: boolean;
  reject(error: unknown): void;
  resolve(value: unknown): void;
}

/** Exclusive Web Locks: FIFO per name, `ifAvailable` and abort signals, released on death. */
export class Locks {
  private readonly queues = new Map<string, Grant[]>();

  constructor(private readonly trace: (line: string) => void) {}

  request<T>(
    agent: Agent,
    name: string,
    options: { ifAvailable?: true; signal?: AbortSignal },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      if (!agent.alive) return;
      const queue = this.queues.get(name) ?? [];
      if (options.ifAvailable && queue.length > 0) {
        setTimeout(() => {
          if (!agent.alive) return;
          Promise.resolve()
            .then(() => callback(null))
            .then(resolve, reject);
        }, 0);
        return;
      }
      const grant: Grant = {
        agent,
        callback,
        held: false,
        reject,
        resolve: (value) => resolve(value as T),
      };
      if (options.signal?.aborted) return reject(new DOMException("aborted", "AbortError"));
      options.signal?.addEventListener("abort", () => {
        if (grant.held) return;
        const waiting = this.queues.get(name);
        const index = waiting?.indexOf(grant) ?? -1;
        if (waiting === undefined || index < 0) return;
        waiting.splice(index, 1);
        reject(new DOMException("aborted", "AbortError"));
      });
      queue.push(grant);
      this.queues.set(name, queue);
      if (queue.length === 1) this.grant(name, grant);
    });
  }

  holder(name: string): Agent | undefined {
    const head = this.queues.get(name)?.[0];
    return head?.held ? head.agent : undefined;
  }

  waiting(name: string): number {
    return (this.queues.get(name) ?? []).filter((grant) => !grant.held).length;
  }

  /** The agent died: the browser drops every lock it held or asked for. */
  release(agent: Agent): void {
    for (const [name, queue] of this.queues) {
      const head = queue[0];
      const kept = queue.filter((grant) => grant.agent !== agent);
      if (kept.length === queue.length) continue;
      if (kept.length === 0) this.queues.delete(name);
      else this.queues.set(name, kept);
      const next = kept[0];
      if (next !== undefined && next !== head && !next.held) this.grant(name, next);
    }
  }

  private grant(name: string, grant: Grant): void {
    setTimeout(() => {
      if (!grant.agent.alive || this.queues.get(name)?.[0] !== grant) return;
      grant.held = true;
      this.trace(`lock ${name} -> ${grant.agent.name}`);
      Promise.resolve()
        .then(() => grant.callback({}))
        .then(
          (value) => {
            this.done(name, grant);
            grant.resolve(value);
          },
          (error: unknown) => {
            this.done(name, grant);
            grant.reject(error);
          },
        );
    }, 0);
  }

  private done(name: string, grant: Grant): void {
    const queue = this.queues.get(name);
    if (queue?.[0] !== grant) return;
    queue.shift();
    if (queue.length === 0) this.queues.delete(name);
    else if (queue[0] !== undefined) this.grant(name, queue[0]);
  }
}

/** A frame a schedule held back, released or dropped by the test. */
export interface Held {
  deliver(): void;
  readonly frame: Frame;
  readonly from: Agent;
  readonly to: Agent;
}

/** BroadcastChannels: a frame reaches every other open endpoint of its name at posting time. */
export class Channels {
  readonly held: Held[] = [];
  private readonly named = new Map<string, Set<Endpoint>>();

  constructor(
    private readonly schedule: () => Schedule,
    private readonly trace: (line: string) => void,
  ) {}

  open(agent: Agent, name: string): Endpoint {
    const endpoint = new Endpoint(agent, name, this);
    const endpoints = this.named.get(name) ?? new Set();
    endpoints.add(endpoint);
    this.named.set(name, endpoints);
    return endpoint;
  }

  close(endpoint: Endpoint): void {
    this.named.get(endpoint.name)?.delete(endpoint);
  }

  post(sender: Endpoint, frame: Frame): void {
    if (!sender.agent.alive) return;
    for (const endpoint of this.named.get(sender.name) ?? []) {
      if (endpoint === sender) continue;
      const copy = structuredClone(frame);
      const deliver = () => {
        this.trace(`${sender.agent.name} -> ${endpoint.agent.name} ${summary(copy)}`);
        endpoint.receive(copy);
      };
      const delay = this.schedule().frame(sender.agent, endpoint.agent, copy);
      if (delay === undefined) {
        this.held.push({ deliver, frame: copy, from: sender.agent, to: endpoint.agent });
      } else setTimeout(deliver, delay);
    }
  }

  /** Delivers every held frame, in the order they were posted. */
  release(): void {
    for (const held of this.held.splice(0)) held.deliver();
  }
}

class Endpoint implements BroadcastChannelLike {
  private readonly listeners = new Set<(event: { data: Frame }) => void>();
  private closed = false;

  constructor(
    readonly agent: Agent,
    readonly name: string,
    private readonly channels: Channels,
  ) {}

  addEventListener(_type: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.add(callback);
  }

  removeEventListener(_type: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.delete(callback);
  }

  postMessage(message: Frame): void {
    if (!this.closed) this.channels.post(this, message);
  }

  close(): void {
    this.closed = true;
    this.channels.close(this);
  }

  receive(frame: Frame): void {
    if (this.closed || !this.agent.alive) return;
    for (const listener of this.listeners) listener({ data: frame });
  }
}

/** The durable store every leader of the origin opens: rows and the leader fence. */
export class Disk {
  fence = 0;
  readonly rows: string[] = [];
  /** Opens and fence writes currently running, which a test may hold. */
  gate: Promise<void> = Promise.resolve();
  private readonly listeners = new Set<() => void>();
  private readonly applied = new Map<string, string>();

  runtime(): Worker {
    return withRemote({
      runner: {
        local: { configured: false },
        query: async () => this.rows.slice(),
        mutation: async (_name, args, options) => {
          const mutationId = Reflect.get(Object(options), "mutationId");
          const accepted = Reflect.get(Object(options), "onAccepted");
          if (typeof accepted === "function" && typeof mutationId === "string") {
            Reflect.apply(accepted, undefined, [mutationId]);
          }
          const body = String(Reflect.get(Object(args), "body"));
          // The store applies one mutation id once; a replay answers the first result.
          const previous =
            typeof mutationId === "string" ? this.applied.get(mutationId) : undefined;
          if (previous !== undefined) return previous;
          if (typeof mutationId === "string") this.applied.set(mutationId, body);
          this.rows.push(body);
          for (const listener of this.listeners) listener();
          return body;
        },
        watch: (_name, _args, callback) => {
          let stopped = false;
          const listener = () => {
            const rows = this.rows.slice();
            setTimeout(() => {
              if (!stopped) callback(rows);
            }, 0);
          };
          this.listeners.add(listener);
          listener();
          return () => {
            stopped = true;
            this.listeners.delete(listener);
          };
        },
      },
      store: {
        close: async () => undefined,
        leader: {
          fence: {
            write: async () => {
              await this.gate;
              this.fence += 1;
              return String(this.fence);
            },
          },
        },
      },
    });
  }
}

/** One origin: its locks, channels and disk, and the tabs open on it. */
export class Origin {
  /** Set to record every hop, for reading a failing schedule. */
  log: string[] | undefined;
  readonly bundle = new BundleIdentity("modules", "schema");
  readonly disk = new Disk();
  readonly locks = new Locks((line) => this.trace(line));
  readonly channels: Channels;
  readonly tabs: Tab[] = [];
  schedule: Schedule = new Immediate();

  constructor() {
    this.channels = new Channels(
      () => this.schedule,
      (line) => this.trace(line),
    );
  }

  trace(line: string): void {
    this.log?.push(`${Date.now()} ${line}`);
  }

  tab(name: string): Tab {
    const tab = new Tab(this, name);
    this.tabs.push(tab);
    return tab;
  }

  /** The storage-owner lock's holder, as a page. */
  owner(): Tab | undefined {
    const holder = this.locks.holder(storageOwnerLockName(this.bundle.runtime("origin")));
    return this.tabs.find((tab) => tab.page === holder);
  }

  /** Advances simulated time until `settled` holds or `ms` passes; answers whether it held. */
  async until(settled: () => boolean, ms: number): Promise<boolean> {
    for (let spent = 0; spent <= ms; spent += 10) {
      if (settled()) return true;
      await vi.advanceTimersByTimeAsync(10);
    }
    return settled();
  }
}

/** A promise's state, readable without awaiting it. */
export class Probe<T> {
  state: "pending" | "resolved" | "rejected" = "pending";
  value: T | undefined;
  error: unknown;

  constructor(promise: Promise<T>) {
    promise.then(
      (value) => {
        this.state = "resolved";
        this.value = value;
      },
      (error: unknown) => {
        this.state = "rejected";
        this.error = error;
      },
    );
  }

  get settled(): boolean {
    return this.state !== "pending";
  }
}

/** A page: its runner over worker generations, and the events the browser fires at it. */
export class Tab {
  readonly page: Agent;
  readonly runner: WorkerRunner;
  readonly workers: Hosted[] = [];
  /** Every value the page's watch delivered, latest last. */
  readonly seen: string[][] = [];
  readonly errors: unknown[] = [];
  private readonly events = new Map<string, Set<() => void>>();
  private generation = 0;

  constructor(
    readonly origin: Origin,
    readonly name: string,
  ) {
    this.page = new Agent(name);
    const locks: PageLockManager = {
      request: (lockName, options, callback) =>
        origin.locks.request(this.page, lockName, options, callback),
    };
    const global: BrowserGlobal = {
      addEventListener: (type, callback) => {
        const set = this.events.get(type) ?? new Set();
        set.add(callback);
        this.events.set(type, set);
      },
      navigator: { locks, onLine: true },
      removeEventListener: (type, callback) => this.events.get(type)?.delete(callback),
    };
    this.runner = new WorkerRunner({ bundle: origin.bundle }, undefined, global, () => {
      const worker = new Hosted(this, `${name}/w${++this.generation}`);
      this.workers.push(worker);
      return worker;
    });
  }

  /** The live generation's worker. */
  get worker(): Hosted | undefined {
    return this.workers.findLast((worker) => worker.agent.alive);
  }

  /** Opens the page's client and, as an application page does, watches the documents once open. */
  open(): Probe<void> {
    return new Probe(
      this.runner.open(undefined).then(() => {
        this.watch();
      }),
    );
  }

  watch(): () => void {
    return this.runner.watch(
      "documents:read",
      {},
      (value) => this.seen.push(Array.isArray(value) ? value.map(String) : []),
      (error) => this.errors.push(error),
    );
  }

  write(body: string): Probe<unknown> {
    return new Probe(this.runner.mutation("documents:write", { body }));
  }

  read(): Probe<unknown> {
    return new Probe(this.runner.query("documents:read", {}));
  }

  /** The application closes its client, gracefully, before the page goes. */
  shut(): Probe<void> {
    return new Probe(this.runner.close());
  }

  dispatch(type: "freeze" | "pagehide" | "pageshow" | "resume"): void {
    for (const callback of this.events.get(type) ?? []) callback();
  }

  /**
   * The page closes: it is hidden, then, after the schedule's death delay, the browser drops the
   * document and everything it held. A reload's next document may open meanwhile.
   */
  close(): void {
    this.dispatch("pagehide");
    setTimeout(() => {
      this.page.alive = false;
      this.origin.locks.release(this.page);
      for (const worker of this.workers) worker.die();
    }, this.origin.schedule.death(this.page));
  }

  /** The latest rows the page's watch saw. */
  get rows(): string[] {
    return this.seen.at(-1) ?? [];
  }
}

/**
 * A dedicated worker running the product's coordinator in process. Its messages to and from the
 * page are scheduled hops; `terminate` stops it after the schedule's death delay, and a dead
 * worker's locks and channels go with it.
 */
export class Hosted implements EmbeddedWorker {
  readonly agent: Agent;
  coordinator: Coordinator | undefined;
  private readonly listeners = new Map<string, Set<(event: never) => void>>();
  private readonly endpoints: Endpoint[] = [];
  private dying = false;
  /** Set once the page terminates it: nothing it posts afterwards reaches the page. */
  private terminated = false;

  constructor(
    private readonly tab: Tab,
    name: string,
  ) {
    this.agent = new Agent(name);
  }

  addEventListener(type: string, callback: (event: never) => void): void {
    const set = this.listeners.get(type) ?? new Set();
    set.add(callback);
    this.listeners.set(type, set);
  }

  removeEventListener(type: string, callback: (event: never) => void): void {
    this.listeners.get(type)?.delete(callback);
  }

  postMessage(request: WorkerRequest): void {
    if (this.dying || !this.tab.page.alive) return;
    const copy = structuredClone(request);
    setTimeout(
      () => this.receive(copy),
      this.tab.origin.schedule.message(this.tab.page, this.agent),
    );
  }

  terminate(): void {
    this.terminated = true;
    this.stop();
  }

  /** The worker stops: at once for the page, after the schedule's death delay for the browser. */
  private stop(): void {
    if (this.dying) return;
    this.dying = true;
    setTimeout(() => this.die(), this.tab.origin.schedule.death(this.agent));
  }

  die(): void {
    this.dying = true;
    if (!this.agent.alive) return;
    this.agent.alive = false;
    this.tab.origin.locks.release(this.agent);
    for (const endpoint of this.endpoints) endpoint.close();
    void this.coordinator?.close().catch(() => undefined);
  }

  private receive(request: WorkerRequest): void {
    if (!this.agent.alive) return;
    this.tab.origin.trace(`${this.tab.name} => ${this.agent.name} ${summary(request)}`);
    if (request.op !== "init") return this.coordinator?.handle(request);
    const { origin } = this.tab;
    const locks: LockManagerLike = {
      request: (name, callback) => origin.locks.request(this.agent, name, {}, callback),
    };
    const open: OpenRuntime = async () => {
      await new Promise((resolve) => setTimeout(resolve, origin.schedule.open?.(this.agent) ?? 0));
      await origin.disk.gate;
      return origin.disk.runtime();
    };
    this.coordinator = new Coordinator(
      request,
      origin.bundle,
      {
        close: () => this.stop(),
        postMessage: (response) => this.post(response),
      },
      locks,
      {
        open: (name) => {
          const endpoint = origin.channels.open(this.agent, name);
          this.endpoints.push(endpoint);
          return endpoint;
        },
      },
      open,
    );
    void this.coordinator.start();
  }

  private post(response: WorkerResponse): void {
    if (!this.agent.alive || this.terminated) return;
    const copy = structuredClone(response);
    setTimeout(
      () => {
        if (!this.tab.page.alive || this.terminated) return;
        this.tab.origin.trace(`${this.agent.name} => ${this.tab.name} ${summary(copy)}`);
        for (const listener of this.listeners.get("message") ?? []) {
          listener({ data: copy } as never);
        }
      },
      this.tab.origin.schedule.message(this.agent, this.tab.page),
    );
  }
}

function summary(message: object): string {
  return JSON.stringify(message, (key, value: unknown) =>
    key === "identity" || key === "coordinationId" || key === "stack" ? undefined : value,
  );
}
