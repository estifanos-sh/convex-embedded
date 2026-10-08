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
import { Program } from "../../../src/browser/program";
import { WorkerRunner, type BrowserGlobal, type PageLockManager } from "../../../src/browser/proxy";
import type { Worker } from "../../../src/browser/runtime";
import { Signal } from "../../../src/lib/signal";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../../src/contract/wire";
import type { EmbeddedAuthState } from "../../../src/runtime/client";
import { Change, type Commit } from "../../../src/runtime/change";
import type { RemoteStartOptions } from "../../../src/storage/types";
import { emptyRemoteTick } from "../fake/remote";
import { withRemote } from "../runtime";

/**
 * A deterministic model of one origin's tabs: every page, every dedicated worker, the Web Locks
 * they share, and the BroadcastChannels between the workers, with the product's page runner and
 * worker coordinator running unchanged over them. Every cross-agent hop (a lock grant, a channel
 * frame, a page-to-worker message) is a timer the schedule places, so a test runs under fake
 * timers and decides what is delayed, held, reordered, or never delivered.
 */

/**
 * One browsing agent: a page or a dedicated worker. A stopped worker runs nothing more, as a
 * terminated or self-closed one does at once, but what it holds stays held until its death.
 */
export class Agent {
  alive = true;
  stopped = false;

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
  /** How long one step of a leader's hosted replication takes to answer. */
  remote?(worker: Agent, step: RemoteStep): number;
}

/** The hosted replication steps a leader awaits: its start, and each pull turn after it. */
export type RemoteStep = "start" | "identity" | "scope" | "pull";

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

/**
 * A drawn schedule: every hop is delayed by up to `spread` ms, FIFO per sender and receiver, each
 * delay drawn as the hop happens, so a failing schedule shrinks toward immediate delivery.
 */
export class Drawn implements Schedule {
  private readonly last = new Map<string, number>();

  constructor(
    private readonly draw: (most: number) => number,
    private readonly spread: number,
    private readonly now: () => number,
  ) {}

  frame(from: Agent, to: Agent): number {
    return this.ordered(`${from.name}>${to.name}`);
  }

  message(from: Agent, to: Agent): number {
    return this.ordered(`${from.name}>${to.name}`);
  }

  death(): number {
    return this.draw(this.spread * 4);
  }

  open(): number {
    return this.draw(this.spread * 4);
  }

  remote(): number {
    return this.draw(this.spread * 4);
  }

  private ordered(pair: string): number {
    const now = this.now();
    const at = Math.max(now + this.draw(this.spread), this.last.get(pair) ?? 0);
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
      if (!agent.alive || agent.stopped) return;
      const queue = this.queues.get(name) ?? [];
      if (options.ifAvailable && queue.length > 0) {
        setTimeout(() => {
          if (!agent.alive || agent.stopped) return;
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
        if (waiting.length === 0) this.queues.delete(name);
        else if (index === 0 && waiting[0] !== undefined) this.grant(name, waiting[0]);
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
      if (!grant.agent.alive || grant.agent.stopped || this.queues.get(name)?.[0] !== grant) return;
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
    if (!sender.agent.alive || sender.agent.stopped) return;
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

  /** Whether a frame reaching it now is delivered: the spec's closed flag and a live agent. */
  get open(): boolean {
    return !this.closed && this.agent.alive && !this.agent.stopped;
  }

  get listening(): boolean {
    return this.listeners.size > 0;
  }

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
    if (!this.open) return;
    for (const listener of this.listeners) listener({ data: frame });
  }
}

/** One push the deployment received: the write, the partition it was made in, and whose token the pushing session authenticated with. */
export interface Sent {
  body: string;
  partition: string;
  as: string;
}

/**
 * The durable store every leader of the origin opens: rows, the leader fence, and the identity
 * partition it has open. A mutation applied through a runtime whose fence is not the latest is a
 * second leader writing, reported to `fault`. A hosted session authenticates with the token its
 * page answers, and fetches it again whenever it reconnects; its identity read moves the store to
 * the token's partition, and its pull pushes the open partition's writes as the token it holds.
 */
export class Disk {
  fence = 0;
  /** The subject whose partition the store has open. */
  partition: string = EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
  /** Every push, in arrival order. */
  readonly sent: Sent[] = [];
  /** Whether the pull turn about to run reconnects first, so its session fetches a token again. */
  reconnects: () => boolean = () => false;
  private readonly owners = new Map<string, string>();

  /** The writes the open partition holds unpushed. */
  get held(): string[] {
    return this.queued.filter((body) => this.owners.get(body) === this.partition);
  }
  private readonly moves = new Signal<string>(EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY);
  readonly rows: string[] = [];
  /** What a watch of the documents answers over the rows: the rows themselves by default. */
  answer: (rows: readonly string[]) => unknown = (rows) => rows.slice();
  /** The writes committed with a push owed, oldest first: the store's durable replay queue. */
  readonly queued: string[] = [];
  /** Every write the deployment received, in arrival order; a body twice is a second push. */
  readonly pushed: string[] = [];
  /** Opens and fence writes currently running, which a test may hold. */
  gate: Promise<void> = Promise.resolve();
  private readonly listeners = new Set<() => void>();
  private readonly applied = new Map<string, string>();

  constructor(private readonly fault: (line: string) => void = () => undefined) {}

  /**
   * The store as `agent` opens it: a call from a stopped worker never returns. Its hosted
   * replication answers each step after `remote` ms; a pull turn pushes the whole queue.
   */
  runtime(agent: Agent, remote: (step: RemoteStep) => number = () => 0): Worker {
    let term: number | undefined;
    const running = () => (agent.stopped ? new Promise<never>(() => undefined) : undefined);
    const answered = async (step: RemoteStep) => {
      await new Promise((resolve) => setTimeout(resolve, remote(step)));
      await running();
    };
    const commits = new Set<(commit: Commit) => void>();
    // The running session: the token provider its page handed it and the identity it holds. A
    // step of a session closed or replaced meanwhile fails, as the actor it ran on is gone.
    let session: { auth: RemoteStartOptions["auth"]; as: string } | undefined;
    const current = (started: typeof session) => {
      if (started === undefined || started !== session)
        throw new Error("the remote session closed");
      return started;
    };
    const token = async (started: NonNullable<typeof session>) => {
      const fetched =
        (await started.auth?.({ forceRefreshToken: false })) ??
        EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
      current(started).as = fetched;
      return fetched;
    };
    const move = (partition: string) => {
      if (partition === this.partition) return;
      this.partition = partition;
      this.moves.write(partition);
    };
    const identity = async () => {
      const started = current(session);
      await answered("identity");
      const as = await token(current(started));
      move(as);
      return {
        identity: as === EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY ? null : subjectIdentity(as),
        identityKey: as,
        contractId: "contract",
      };
    };
    const worker = withRemote({
      runner: {
        identity: {
          read: async () => ({
            identity:
              this.partition === EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY
                ? null
                : subjectIdentity(this.partition),
            identityKey: this.partition,
          }),
          write: async (identityKey) => move(identityKey),
        },
        changes: {
          subscribe: (listener) => {
            commits.add(listener);
            return () => commits.delete(listener);
          },
        },
        remote: {
          scope: { write: async () => await answered("scope") },
          identity: { read: async () => await worker.store.remote?.identity() },
          partition: this.moves,
        },
        local: { configured: false },
        query: async () => {
          await running();
          return this.answer(this.rows);
        },
        mutation: async (_name, args, options) => {
          await running();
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
          if (term !== this.fence) {
            this.fault(`"${body}" was applied under fence ${term} while fence ${this.fence} leads`);
          }
          // A write naming a row's place edits that row in place, as a keystroke does.
          const at: unknown = Reflect.get(Object(args), "at");
          if (typeof at === "number") this.rows[at] = body;
          else this.rows.push(body);
          this.queued.push(body);
          this.owners.set(body, this.partition);
          for (const listener of this.listeners) listener();
          const commit: Commit = { change: Change.wholesale(["documents"]), source: "local" };
          setTimeout(() => {
            for (const listener of commits) listener(commit);
          }, 0);
          return body;
        },
        watch: (_name, _args, callback) => {
          let stopped = false;
          const listener = () => {
            const rows = this.answer(this.rows);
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
        binding: {
          remoteIngress: { closed: () => undefined, frame: () => true, wake: () => undefined },
          remoteRun: () => new Promise<void>(() => undefined),
        },
        remote: {
          close: async () => {
            session = undefined;
          },
          start: async (options: RemoteStartOptions) => {
            const started = { auth: options.auth, as: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY };
            session = started;
            await answered("start");
            await token(current(started));
          },
          identity,
          scope: { write: async () => undefined },
          pull: async () => {
            const started = current(session);
            await answered("pull");
            if (this.reconnects()) await token(current(started));
            const { as } = current(started);
            const owned = this.queued.filter((body) => this.owners.get(body) === this.partition);
            for (const body of owned) {
              this.queued.splice(this.queued.indexOf(body), 1);
              this.sent.push({ body, partition: this.partition, as });
            }
            this.pushed.push(...owned);
            return {
              ...emptyRemoteTick(),
              connected: true,
              pending: {
                inflight: 0,
                mutations: 0,
                refused: 0,
                scope: 0,
                settlements: 0,
                uploads: 0,
              },
            };
          },
        },
        close: async () => undefined,
        leader: {
          fence: {
            write: async () => {
              await this.gate;
              await running();
              this.fence += 1;
              term = this.fence;
              return String(this.fence);
            },
          },
        },
      },
    });
    return worker;
  }
}

function subjectIdentity(subject: string): {
  issuer: string;
  subject: string;
  tokenIdentifier: string;
} {
  return { issuer: "https://issuer.example", subject, tokenIdentifier: `issuer|${subject}` };
}

/** One origin: its locks, channels and disk, and the tabs open on it. */
export class Origin {
  /** Set to record every hop, for reading a failing schedule. */
  log: string[] | undefined;
  readonly bundle = new BundleIdentity("modules", "schema");
  /** Every broken coordination law seen: a second leader, or a write under a stale fence. */
  readonly faults: string[] = [];
  readonly disk = new Disk((line) => this.faults.push(line));
  readonly locks = new Locks((line) => this.trace(line));
  readonly channels: Channels;
  readonly tabs: Tab[] = [];
  schedule: Schedule = new Immediate();
  /** Every compile of the artifact: a page's, or a worker's that was handed none. */
  compiles = 0;
  /** Told of every message a worker posts to its page. */
  posted: (response: WorkerResponse) => void = () => undefined;

  /** `hosted`: every tab configures replication, so each leader pushes what the store queues. */
  constructor(readonly hosted = false) {
    this.channels = new Channels(
      () => this.schedule,
      (line) => this.trace(line),
    );
  }

  trace(line: string): void {
    this.log?.push(`${Date.now()} ${line}`);
  }

  /** A tab; `auth` is the page client's auth state, whose provider answers its worker's tokens. */
  tab(name: string, auth?: EmbeddedAuthState): Tab {
    const tab = new Tab(this, name, auth);
    this.tabs.push(tab);
    return tab;
  }

  /** The storage-owner lock's holder, as a page. */
  owner(): Tab | undefined {
    const holder = this.locks.holder(storageOwnerLockName(this.bundle.runtime("origin")));
    return this.tabs.find((tab) => tab.page === holder);
  }

  /** The running workers whose coordinator leads. */
  leaders(): Hosted[] {
    return this.tabs.flatMap((tab) =>
      tab.workers.filter(
        (worker) =>
          worker.agent.alive &&
          !worker.agent.stopped &&
          worker.coordinator?.state.kind === "leader",
      ),
    );
  }

  /**
   * Advances simulated time until `settled` holds or `ms` passes; answers whether it held. Every
   * tick checks that at most one worker leads.
   */
  async until(settled: () => boolean, ms: number): Promise<boolean> {
    for (let spent = 0; spent <= ms; spent += 10) {
      const leaders = this.leaders();
      if (leaders.length > 1) {
        this.faults.push(`${leaders.map((worker) => worker.agent.name).join(", ")} lead at once`);
      }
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
    auth?: EmbeddedAuthState,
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
    const remote = origin.hosted ? { url: "https://hosted.example" } : undefined;
    this.runner = new WorkerRunner(
      { bundle: origin.bundle, remote },
      auth,
      global,
      () => {
        const worker = new Hosted(this, `${name}/w${++this.generation}`);
        this.workers.push(worker);
        return worker;
      },
      async () => {
        origin.compiles += 1;
        return new Program(new WebAssembly.Module(EMPTY_MODULE), true, {
          files: [""],
          initialPages: 1,
        });
      },
    );
  }

  /** The live generation's worker. */
  get worker(): Hosted | undefined {
    return this.workers.findLast((worker) => worker.agent.alive);
  }

  /** Opens the page's client and, as an application page does, watches the documents once open. */
  open(): Probe<void> {
    return new Probe(
      this.runner.open().then(() => {
        this.watch();
      }),
    );
  }

  /** Watches the documents; watches under the same `args` share one subscription to the worker. */
  watch(args: Record<string, string> = {}): () => void {
    return this.runner.watch(
      "documents:read",
      args,
      (value) => this.seen.push(bodies(value)),
      (error) => this.errors.push(error),
    );
  }

  write(body: string): Probe<unknown> {
    return new Probe(this.runner.mutation("documents:write", { body }));
  }

  /** Rewrites the row at `at` with `body`, as a keystroke edits one row's text. */
  edit(at: number, body: string): Probe<unknown> {
    return new Probe(this.runner.mutation("documents:write", { at, body }));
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
 * page are scheduled hops; `terminate` stops it at once, its store calls never return, and after
 * the schedule's death delay its locks and channels go with it.
 */
export class Hosted implements EmbeddedWorker {
  readonly agent: Agent;
  coordinator: Coordinator | undefined;
  private readonly listeners = new Map<string, Set<(event: never) => void>>();
  private readonly endpoints: Endpoint[] = [];
  /** Set once the page terminates it: nothing it posted reaches the page afterwards. */
  private terminated = false;
  /** Set once its page holds its init answer, and so watches its lock for its death. */
  answered = false;
  private init: number | undefined;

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
    if (this.agent.stopped || !this.tab.page.alive) return;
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

  /** The worker stops at once; the browser releases what it holds after the death delay. */
  private stop(): void {
    if (this.agent.stopped) return;
    this.agent.stopped = true;
    setTimeout(() => this.die(), this.tab.origin.schedule.death(this.agent));
  }

  die(): void {
    this.agent.stopped = true;
    if (!this.agent.alive) return;
    this.agent.alive = false;
    this.tab.origin.locks.release(this.agent);
    for (const endpoint of this.endpoints) endpoint.close();
    void this.coordinator?.close().catch(() => undefined);
  }

  private receive(request: WorkerRequest): void {
    if (!this.agent.alive || this.agent.stopped) return;
    this.tab.origin.trace(`${this.tab.name} => ${this.agent.name} ${summary(request)}`);
    if (request.op !== "init") return this.coordinator?.handle(request);
    this.init = request.id;
    const { origin } = this.tab;
    const locks: LockManagerLike = {
      request: (name, callback) => origin.locks.request(this.agent, name, {}, callback),
    };
    const open: OpenRuntime = async (init, _post, handed) => {
      // A worker its page hands no module compiles its own.
      if (init.compiling !== true || (await handed) === undefined) origin.compiles += 1;
      await new Promise((resolve) => setTimeout(resolve, origin.schedule.open?.(this.agent) ?? 0));
      await origin.disk.gate;
      return origin.disk.runtime(
        this.agent,
        (step) => origin.schedule.remote?.(this.agent, step) ?? 0,
      );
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
    if (!this.agent.alive || this.agent.stopped) return;
    this.tab.origin.posted(response);
    const copy = structuredClone(response);
    setTimeout(
      () => {
        if (!this.tab.page.alive || this.terminated) return;
        this.tab.origin.trace(`${this.agent.name} => ${this.tab.name} ${summary(copy)}`);
        if (copy.op === "result" && copy.id === this.init) this.answered = true;
        for (const listener of this.listeners.get("message") ?? []) {
          listener({ data: copy } as never);
        }
      },
      this.tab.origin.schedule.message(this.agent, this.tab.page),
    );
  }
}

/** The smallest module the artifact's compile can stand in for: the header alone. */
const EMPTY_MODULE = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);

/** The row bodies a watch answer holds: the rows, or a page's rows. */
function bodies(value: unknown): string[] {
  const rows: unknown = Array.isArray(value) ? value : Reflect.get(Object(value), "page");
  if (!Array.isArray(rows)) return [];
  return rows.map((row: unknown) =>
    typeof row === "string" ? row : String(Reflect.get(Object(row), "body")),
  );
}

function summary(message: object): string {
  return JSON.stringify(message, (key, value: unknown) =>
    key === "identity" || key === "coordinationId" || key === "stack" ? undefined : value,
  );
}

/** What crossed the workers' channels while a `Counter` counted. */
export interface Work {
  /** Frames a worker posted to a channel. */
  sent: number;
  /** Frames that reached an open endpoint, listening or not: the spec's destinations. */
  delivered: number;
  /** Frames a listening worker handled. */
  handled: number;
  /** Watches replayed to a leader, as handled `watch.open` requests. */
  replayed: number;
  /** The serialized bytes of the frames delivered. */
  bytes: number;
  /** Messages a worker posted to its page. */
  posts: number;
  /** The serialized bytes of the messages a worker posted to its page. */
  posted: number;
}

/** Counts what crosses every channel endpoint the workers open, from `counting` on. */
export class Counter {
  counting = false;
  readonly work: Work = {
    bytes: 0,
    delivered: 0,
    handled: 0,
    posted: 0,
    posts: 0,
    replayed: 0,
    sent: 0,
  };

  constructor(origin: Origin) {
    const open = origin.channels.open.bind(origin.channels);
    origin.channels.open = (agent, name) => this.endpoint(open(agent, name));
    origin.posted = (response) => {
      if (!this.counting) return;
      this.work.posts += 1;
      this.work.posted += size(response);
    };
  }

  private endpoint(endpoint: Endpoint): Endpoint {
    const post = endpoint.postMessage.bind(endpoint);
    const receive = endpoint.receive.bind(endpoint);
    endpoint.postMessage = (frame) => {
      if (this.counting && endpoint.open) this.work.sent += 1;
      post(frame);
    };
    endpoint.receive = (frame) => {
      if (this.counting && endpoint.open) {
        this.work.delivered += 1;
        this.work.bytes += size(frame);
        if (endpoint.listening) {
          this.work.handled += 1;
          if (frame.op === "request" && frame.request.op === "watch.open") this.work.replayed += 1;
        }
      }
      receive(frame);
    };
    return endpoint;
  }
}

/** A message's size as the structured clone carries it, measured as its JSON. */
function size(message: object): number {
  return JSON.stringify(message).length;
}
