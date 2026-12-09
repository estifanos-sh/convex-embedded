import { record } from "../lib/record";
import { EmbeddedError, EmbeddedInvariantError, IndeterminateMutationError } from "../lib/error";
import type { Span } from "../client/trace";
import { assertSameRuntimeIdentity } from "./identity";
import type { AuthSource } from "../storage/types";
import type { Carried, Fate } from "../storage/call";
import {
  deserializeError,
  serializeError,
  type Held,
  type RemoteInit,
  type RuntimeIdentity,
  type Term,
  type WatchAnswer,
  type WorkerFrame,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";
import { REPLAY_SAFE, type Outcome, type Report, type RunnerPath } from "../client/runner";
import type { StopOnUpdate } from "../client/watch";
import type { Worker } from "./runtime";
import type { Peer } from "../browser/coordinator/peer";
import type { Message } from "../browser/coordinator/protocol";
import type { Transition } from "../lib/transition";
import type { Logs } from "../../../../docs/spec/sync/hosted.yaml";
import type { Receipt, Runner, Superseded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Leaders } from "../../../../docs/spec/storage/lifecycle.yaml";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";

/** {@link Superseded} {@link Runner} */
type Attachment =
  | { kind: "unattached"; gone: AbortController }
  | { kind: "asked"; queued: Array<() => void>; gone: AbortController }
  | { kind: "attached"; provider: number; gone: AbortController }
  | { kind: "gone"; gone: AbortController };

/** One page's runner as the leader serves it: the local page's, or a follower's over its peer. */
export interface RunnerState {
  readonly id: string;
  readonly client: string;
  readonly generation: number;
  attach: Attachment;
  /** Whether the page behind this runner asked for spans. */
  observed: boolean;
  /** The page is hidden, which the core is told once the runner attached ({@link Shown}). */
  hidden: boolean;
  peer?: Peer;
  post: (response: WorkerResponse) => void;
  remoteConfigured: boolean;
  /** The page's watches by the page's number, each one subscriber of the core's. */
  watches: Map<number, RunnerWatch>;
  /** The answers of each transition still landing, posted together at its end. */
  landing: Map<Transition, WatchAnswer[]>;
  /**
   * What each transition still ending posts to the page, in order: its answers, the landings and
   * results of the calls it told and the mutations it took, all in one message at its close.
   */
  framing: Map<Transition, WorkerResponse[]>;
  /** The session handles the page holds open, each closed for it when the page is gone. */
  sessions: number;
  /** The readers of each report the page holds, each ended for it when the page is gone. */
  observers: Record<Report, number>;
}

/** One watch a page opened, which the leader subscribes to the core as that page's. */
export interface RunnerWatch {
  args: Record<string, unknown>;
  name: string;
  stop: StopOnUpdate;
}

export interface LeaderAddress {
  identity: RuntimeIdentity;
  storagePath: string;
}

export interface LeaderHost {
  dead(error: Error): void;
  attend(client: string): void;
}

type Attach = Extract<Message, { op: "attach" }>;

/**
 * The worker that owns the store for its scope: it carries every runner's requests to the
 * runtime as the token provider the core numbered for its page, subscribes each page's watches to
 * the core, which shares one watch per query across them, and relays the token reads the core
 * asks of each page. What each carried request's fate is, which answers stay as receipts and when
 * they go, whose term stands: the core decides (`crates/kernel/src/scope.rs`); the leader performs.
 */
export class Leader {
  readonly identity: RuntimeIdentity;
  readonly storagePath: string;
  readonly runners = new Map<string, RunnerState>();
  private readonly clients = new Map<string, RunnerState>();
  /** {@link Superseded} */
  private readonly newest = new Map<string, number>();
  /** Each page's runner by the core's number for its provider. */
  private readonly providers = new Map<number, RunnerState>();
  /** The token requests a page has yet to answer, by id. */
  private readonly tokens = new Map<
    number,
    { reject(error: unknown): void; resolve(token: string | null): void; runner: RunnerState }
  >();
  private tokenRequests = 0;
  /** The runner whose page's provider the replication session takes its tokens from. */
  private owner: string | undefined;
  private life: Life = { kind: "open" };

  constructor(
    readonly runtime: Worker,
    readonly term: Term,
    address: LeaderAddress,
    host: LeaderHost,
  ) {
    this.identity = address.identity;
    this.storagePath = address.storagePath;
    runtime.page = {
      frame: (frame) => this.frame(frame),
      observed: () => {
        for (const runner of this.runners.values()) if (runner.observed) return true;
        return false;
      },
      span: (span) => this.span(span),
    };
    runtime.term = { incarnation: term.leaderId, leader: term.fence };
    runtime.store.identity.held((provider) =>
      this.own(provider === undefined ? undefined : this.providers.get(provider)?.id),
    );
    runtime.store.scope.attended((client) => host.attend(client));
    runtime.store.scope.deposed((error) => host.dead(error));
    runtime.supervise((error) => {
      runtime.abandon();
      if (this.life.kind === "open") this.life = { kind: "ended", error };
      host.dead(error);
    });
  }

  /**
   * `runner` attaches to this term carrying `held`, every request it has not settled: the core
   * numbers its page's provider and judges each one, `attached` is told once it has, and each is
   * then run, answered or settled as its fate says, before anything that reached the leader since.
   * An older worker of its client hands the core nothing more ({@link Superseded}). A hidden
   * page's provider is told hidden before any request it carried runs, so its carried source
   * never ranks as a visible page's ({@link Shown}).
   */
  async attach(
    runner: RunnerState,
    held: readonly Held[],
    attach: { carries: boolean; held: boolean; reset: boolean },
    attached: () => void = () => undefined,
  ): Promise<void> {
    const older = this.clients.get(runner.client);
    this.clients.set(runner.client, runner);
    this.newest.set(runner.client, runner.generation);
    if (older !== undefined && older !== runner) {
      if (older.attach.kind === "asked")
        older.attach = { kind: "unattached", gone: older.attach.gone };
      this.disconnect(older);
    }
    const gone = runner.attach.kind === "gone" ? new AbortController() : runner.attach.gone;
    const asked: Attachment = { kind: "asked", queued: [], gone };
    runner.attach = asked;
    this.runners.set(runner.id, runner);
    const { provider, fates } = await this.runtime.store.scope.attach(runner.id, {
      client: runner.client,
      hosted: runner.remoteConfigured,
      ...attach,
      carried: held.map(({ request, sent }) => ({ ...carry(request, sent), owner: runner.client })),
    });
    if (this.runners.get(runner.id) !== runner || runner.attach !== asked) {
      this.runtime.store.scope.gone(runner.id, provider);
      return;
    }
    runner.attach = { kind: "attached", provider, gone };
    this.providers.set(provider, runner);
    if (runner.hidden) this.runtime.store.identity.show(provider, false);
    attached();
    this.snapshot(runner);
    held.forEach(({ request }, at) => {
      const fate = fates[at];
      if (fate === undefined)
        runner.post({
          error: serializeError(new EmbeddedInvariantError("The core judged no fate.")),
          id: request.id,
          op: "result",
        });
      else this.fated(runner, request, fate);
    });
    for (const run of asked.queued) run();
  }

  /** Admits a follower's attach over `peer`, or throws the refusal to send it. */
  admit(message: Attach, peer: Peer): RunnerState {
    assertSameRuntimeIdentity(message.identity, this.identity);
    if ((this.newest.get(message.client) ?? 0) > message.generation) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "A newer worker of this ConvexEmbeddedClient already attached.",
      );
    }
    if (message.storagePath !== this.storagePath) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient cannot attach to a runtime with a different storage path.",
      );
    }
    const remote = message.remote;
    if (remote !== undefined && !this.runtime.remote.adopt(remote)) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
      );
    }
    if (remote !== undefined) this.ensureRemote(remote);
    return {
      client: message.client,
      generation: message.generation,
      attach: { kind: "unattached", gone: new AbortController() },
      hidden: message.hidden,
      id: message.workerId,
      observed: false,
      peer,
      post: (response) => peer.send({ op: "response", response, term: this.term }),
      remoteConfigured: remote !== undefined,
      landing: new Map(),
      framing: new Map(),
      watches: new Map(),
      sessions: 0,
      observers: { peers: 0, keys: 0 },
    };
  }

  /** One request of `runner`, handed the core after everything before it. */
  handle(runner: RunnerState, request: WorkerRequest): void {
    if (runner.attach.kind === "asked") runner.attach.queued.push(() => this.run(runner, request));
    else this.run(runner, request);
  }

  private fated(runner: RunnerState, request: WorkerRequest, fate: Fate): void {
    switch (fate) {
      case "run":
      case "receipt":
        return this.run(runner, request);
      case "done":
        return runner.post({ id: request.id, op: "result" });
      case "indeterminate":
        return runner.post({
          error: serializeError(indeterminate(request)),
          id: request.id,
          op: "result",
        });
      case "fresh":
      case "carried":
        if (request.op === "install")
          return this.run(runner, { ...request, fresh: fate === "fresh" });
        return this.run(runner, request);
    }
  }

  /**
   * Hands `request` the core at once: a call's input is given before this returns, so nothing
   * the runner asked after it, its departure least of all, reaches the core before it. A call's
   * result, and a query's landing ahead of it, is posted in the transition of the turn that told
   * it, with that turn's answers ({@link Transition}), once: a call that settles in no turn's
   * transition is posted as it settles.
   */
  private run(runner: RunnerState, request: WorkerRequest): void {
    if (request.acknowledged !== undefined) this.took(runner, request.acknowledged);
    let posted = false;
    const settle = (outcome: Outcome, transition?: Transition) => {
      if (posted) return;
      posted = true;
      const result: WorkerResponse =
        "error" in outcome
          ? { error: serializeError(outcome.error), id: request.id, op: "result" }
          : { id: request.id, op: "result", result: outcome.value };
      if (transition === undefined) runner.post(result);
      else this.send(runner, transition, result);
    };
    void this.answer(runner, request, settle).then(
      (value) => settle({ value }),
      (error: unknown) => settle({ error }),
    );
  }

  private answer(
    runner: RunnerState,
    request: WorkerRequest,
    settled: (outcome: Outcome, transition?: Transition) => void,
  ): Promise<unknown> {
    try {
      switch (request.op) {
        case "call":
          return this.call(runner, request, settled);
        case "install":
          return this.runtime.store.identity.set(
            this.provider(runner),
            request.source ? this.source(runner) : undefined,
            request.fresh,
          );
        case "watch.open":
          this.openWatch(runner, request);
          return Promise.resolve(undefined);
        case "watch.close":
          this.stopRunnerWatch(runner, request.watchId);
          return Promise.resolve(undefined);
        case "observe":
          runner.observed = request.spans;
          this.runtime.trace.moved();
          return Promise.resolve(undefined);
        case "network":
          this.runtime.remote.network.write(request.online);
          return Promise.resolve(undefined);
        case "visibility":
          runner.hidden = !request.visible;
          this.runtime.store.identity.show(this.provider(runner), request.visible);
          return Promise.resolve(undefined);
        case "auth":
          this.relayed(request);
          return Promise.resolve(undefined);
        case "close":
          this.disconnect(runner);
          return Promise.resolve(undefined);
        case "keep":
        case "depart":
        case "init":
        case "program":
        case "reset":
          throw new EmbeddedInvariantError(`The leader's runner never answers ${request.op}.`);
      }
    } catch (error) {
      return Promise.reject(error);
    }
  }

  /** The core's number for the provider of `runner`'s page. */
  private provider(runner: RunnerState): number {
    if (runner.attach.kind !== "attached")
      throw new EmbeddedInvariantError("A page's runner asked before it attached.");
    return runner.attach.provider;
  }

  /** The page's provider as the core reads its tokens and reports `onChange`. */
  private source(runner: RunnerState): AuthSource {
    return {
      token: (forceRefreshToken) =>
        new Promise<string | null>((resolve, reject) => {
          if (runner.attach.gone.signal.aborted) return reject(left());
          const authRequestId = ++this.tokenRequests;
          this.tokens.set(authRequestId, { reject, resolve, runner });
          runner.post({ authRequestId, forceRefreshToken, op: "auth" });
        }),
      change: (authenticated) => runner.post({ authenticated, op: "identity" }),
    };
  }

  /** A page answered a token request: with its token, or its provider's failure. */
  private relayed(request: Extract<WorkerRequest, { op: "auth" }>): void {
    const pending = this.tokens.get(request.authRequestId);
    if (pending === undefined) return;
    this.tokens.delete(request.authRequestId);
    if (request.error) pending.reject(deserializeError(request.error));
    else pending.resolve(request.token ?? null);
  }

  /**
   * A call made as the provider of its page; a mutation names its client, whose receipt keeps its
   * answer where the core says it may be replayed.
   */
  private call(
    runner: RunnerState,
    request: Extract<WorkerRequest, { op: "call" }>,
    settled: (outcome: Outcome, transition?: Transition) => void,
  ) {
    if (this.runtime.abandoned) {
      return Promise.reject(
        (this.life.kind === "ended" ? this.life.error : undefined) ??
          new EmbeddedError(
            "EMBEDDED_STORAGE",
            "embedded store instance failed repeatedly and cannot be recovered",
          ),
      );
    }
    const { path } = request;
    let args = request.args;
    if (path === "share")
      runner.sessions = Math.max(0, runner.sessions + (args[0] === true ? 1 : -1));
    if (path === "report" && (args[0] === "peers" || args[0] === "keys"))
      runner.observers[args[0]] = Math.max(
        0,
        runner.observers[args[0]] + (args[1] === true ? 1 : -1),
      );
    if (MADE_AS.has(path)) {
      const options: Record<string, unknown> = {
        ...record(args.at(-1)),
        provider: this.provider(runner),
      };
      if (SETTLED.has(path)) options.settled = settled;
      if (path === "mutation") {
        options.receipt = runner.client;
        options.taken = (transition: Transition) =>
          this.send(runner, transition, { id: request.id, op: "taken" });
      }
      if (path === "query")
        options.landing = (transition: Transition) => {
          const { landed } = transition;
          if (landed !== undefined) this.send(runner, transition, { landed, op: "landed" });
        };
      if (ABANDONABLE.has(path)) options.signal = runner.attach.gone.signal;
      args = [...args.slice(0, -1), options];
    }
    return Promise.resolve(walk(this.runtime.runner, path, args));
  }

  /** The remote snapshot for a runner that configured replication. */
  private snapshot(runner: RunnerState): void {
    // A page that attaches after a claim learns the session's page as one that was attached did.
    runner.post({ op: "owner", runner: this.owner });
    const frame = this.runtime.remote.frame;
    if (!runner.remoteConfigured || frame === undefined) return;
    runner.post({ frame, op: "connection" });
  }

  /** Records `owner` as the runner the session takes its tokens from, and tells every page. */
  private own(owner: string | undefined): void {
    if (owner === this.owner) return;
    this.owner = owner;
    for (const runner of this.runners.values()) runner.post({ op: "owner", runner: owner });
  }

  /** Replicates for `remote`; a page that started offline says so before the session may dial. */
  ensureRemote(remote: RemoteInit): void {
    if (remote.offline === true) this.runtime.remote.network.write(false);
    void Promise.resolve()
      .then(() => this.runtime.remote.ensure(remote))
      .catch(() => undefined);
  }

  /** The page of `runner` is gone, after every request it made. */
  disconnect(runner: RunnerState): void {
    const { attach } = runner;
    if (attach.kind === "asked") {
      attach.queued.push(() => this.disconnect(runner));
      return;
    }
    if (this.runners.get(runner.id) !== runner) return;
    const provider = attach.kind === "attached" ? attach.provider : undefined;
    this.runtime.store.scope.gone(runner.id, provider);
    for (const watchId of Array.from(runner.watches.keys())) this.stopRunnerWatch(runner, watchId);
    for (; runner.sessions > 0; runner.sessions -= 1)
      void this.runtime.runner.share(false).catch(() => undefined);
    for (const report of ["peers", "keys"] as const)
      for (; runner.observers[report] > 0; runner.observers[report] -= 1)
        void this.runtime.runner.report(report, false).catch(() => undefined);
    if (provider !== undefined) this.providers.delete(provider);
    for (const [id, pending] of this.tokens) {
      if (pending.runner !== runner) continue;
      this.tokens.delete(id);
      pending.reject(left());
    }
    this.runners.delete(runner.id);
    this.runtime.trace.moved();
    if (this.clients.get(runner.client) === runner) this.clients.delete(runner.client);
    runner.attach = { kind: "gone", gone: attach.gone };
    attach.gone.abort();
    runner.peer?.send({ op: "ended", term: this.term, workerId: runner.id });
    runner.peer?.close();
  }

  ended(worker: string): void {
    const runner = this.runners.get(worker);
    if (runner !== undefined) this.disconnect(runner);
  }

  lost(client: string): void {
    this.newest.delete(client);
    if (!this.runtime.abandoned) this.runtime.store.scope.ended(client);
  }

  /** {@link Receipt}: the page of `worker` took these mutations' answers, so their receipts go. */
  acknowledge(worker: string, mutationIds: readonly string[]): void {
    const runner = this.runners.get(worker);
    if (runner !== undefined) this.took(runner, mutationIds);
  }

  private took(runner: RunnerState, mutationIds: readonly string[]): void {
    if (!this.runtime.abandoned) this.runtime.store.scope.ack(runner.client, mutationIds);
  }

  /**
   * The receipts of `client` that stay, the runner's own client's unless it names another: only a
   * page holding an ended client's lock does, having found none of its frames left.
   */
  keep(worker: string, mutationIds: readonly string[], client?: string): void {
    const runner = this.runners.get(worker);
    if (runner !== undefined && !this.runtime.abandoned)
      this.runtime.store.scope.keep(client ?? runner.client, mutationIds);
  }

  /** The leader heard the term `term`, which the core judges against its own. */
  heard(term: Term): void {
    this.runtime.store.scope.heard(term.fence, term.leaderId);
  }

  close(): Promise<void> {
    const { life } = this;
    if (life.kind === "fenced") return life.done;
    if (life.kind === "closed") return Promise.resolve();
    const done = Promise.withResolvers<void>();
    this.life = { kind: "fenced", done: done.promise };
    new Promise<void>((resolve) => resolve(this.shutdown()))
      .then(() => {
        this.life = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  /** The runtime's close ends its watches: a closing store unwatches nothing. */
  private async shutdown(): Promise<void> {
    for (const pending of this.tokens.values())
      pending.reject(new EmbeddedError("EMBEDDED_REPLICATION", "Remote replication closed."));
    this.tokens.clear();
    for (const runner of this.runners.values()) {
      runner.watches.clear();
      runner.peer?.close();
    }
    this.runners.clear();
    this.clients.clear();
    await this.runtime.close();
  }

  private openWatch(runner: RunnerState, request: Extract<WorkerRequest, { op: "watch.open" }>) {
    this.stopRunnerWatch(runner, request.watchId);
    const provider = this.provider(runner);
    runner.watches.set(request.watchId, {
      args: request.args,
      name: request.name,
      stop: this.runtime.runner.watch(
        request.name,
        request.args,
        (value, info) =>
          this.land(
            runner,
            info?.patch === undefined
              ? { value, watchId: request.watchId }
              : { patch: info.patch, watchId: request.watchId },
            info?.transition,
          ),
        (error, info) =>
          this.land(
            runner,
            { error: serializeError(error), watchId: request.watchId },
            info?.transition,
          ),
        { hosted: runner.remoteConfigured, patched: true, provider },
      ),
    });
  }

  /** Posts `answer` with the rest of its transition's answers to the page, at the transition's end. */
  private land(runner: RunnerState, answer: WatchAnswer, transition: Transition | undefined): void {
    if (transition === undefined) return runner.post({ answers: [answer], op: "watches" });
    const { landed } = transition;
    const landing = runner.landing.get(transition);
    if (landing !== undefined) {
      landing.push(answer);
      return;
    }
    const answers = [answer];
    runner.landing.set(transition, answers);
    transition.defer(() => {
      runner.landing.delete(transition);
      this.send(runner, transition, {
        answers,
        op: "watches",
        ...(landed === undefined ? {} : { landed }),
      });
    });
  }

  /**
   * Posts `response` to `runner`'s page at `transition`'s close, in one message with everything
   * else the transition posts it ({@link Transition}); at once when it closed.
   */
  private send(runner: RunnerState, transition: Transition, response: WorkerResponse): void {
    const framing = runner.framing.get(transition);
    if (framing !== undefined) {
      framing.push(response);
      return;
    }
    const frames = [response];
    runner.framing.set(transition, frames);
    transition.after(() => {
      runner.framing.delete(transition);
      const [only] = frames;
      runner.post(frames.length === 1 && only !== undefined ? only : { frames, op: "frames" });
    });
  }

  private stopRunnerWatch(runner: RunnerState, watchId: number): void {
    const watch = runner.watches.get(watchId);
    if (watch === undefined) return;
    runner.watches.delete(watchId);
    watch.stop();
  }

  private span(span: Span): void {
    for (const runner of this.runners.values()) {
      if (runner.observed) runner.post({ op: "span", span });
    }
  }

  /**
   * Replication frames reach only clients that configured replication. The console output of an
   * answer reaches only the page of the provider whose call it answers ({@link Logs}).
   */
  private frame({ logs, ...frame }: WorkerFrame): void {
    for (const { provider, logged } of logs ?? []) {
      const runner = provider === undefined ? undefined : this.providers.get(provider);
      runner?.post({ frame: { ...frame, logs: [{ logged }] }, op: "connection" });
    }
    if (logs !== undefined) return;
    if (frame.peers !== undefined || frame.keys !== undefined) {
      for (const runner of this.runners.values())
        if (runner.observers.peers + runner.observers.keys > 0)
          runner.post({ frame, op: "connection" });
      return;
    }
    for (const runner of this.runners.values()) {
      if (runner.remoteConfigured || frame.replication === undefined)
        runner.post({ frame, op: "connection" });
    }
  }
}

/** What `request` replays as when a worker carries it to a new term, the core's to judge. */
function carry(request: WorkerRequest, sent: boolean): Omit<Carried, "owner"> {
  switch (request.op) {
    case "call": {
      if (request.path !== "mutation")
        return { kind: REPLAY_SAFE.has(request.path) ? "safe" : "unsafe", sent };
      const mutationId = record(request.args[2])?.mutationId;
      return typeof mutationId === "string"
        ? { kind: "mutation", sent, mutationId }
        : { kind: "unsafe", sent };
    }
    case "watch.open":
      return { kind: "watch", sent };
    case "install":
      return { kind: "install", sent, ...(request.fresh ? { fresh: true } : {}) };
    case "reset":
      return { kind: "reset", sent };
    // A token answer belongs to the leader that asked.
    case "auth":
      return { kind: "unsafe", sent };
    default:
      return { kind: "safe", sent };
  }
}

/** The paths whose outcome the runner tells in the transition that told it. */
const SETTLED: ReadonlySet<RunnerPath> = new Set<RunnerPath>(["query", "mutation", "action"]);

/** The paths whose options name the provider a call is made as. */
const MADE_AS: ReadonlySet<RunnerPath> = new Set<RunnerPath>([
  "query",
  "mutation",
  "action",
  "upload",
  "rows.read",
  "rows.write",
  "rows.delete",
  "rows.clear",
]);

/**
 * The paths whose call that has not begun ends when its page is gone. A mutation is not one, for
 * a write the app made runs and commits with its answer dropped.
 */
const ABANDONABLE: ReadonlySet<RunnerPath> = new Set<RunnerPath>(["query", "action", "rows.read"]);

function walk(root: unknown, path: RunnerPath, args: unknown[]): unknown {
  let receiver: unknown = root;
  let target: unknown = root;
  for (const segment of path.split(".")) {
    receiver = target;
    target = record(receiver)?.[segment];
  }
  if (typeof target !== "function") {
    throw new EmbeddedInvariantError(`This embedded runtime does not answer ${path}.`);
  }
  return Reflect.apply(target, receiver, args);
}

function left(): Error {
  return new EmbeddedError("EMBEDDED_REPLICATION", "The page of the provider left.");
}

function indeterminate(request: WorkerRequest): Error {
  if (request.op === "call" && request.path === "mutation")
    return new IndeterminateMutationError(
      "The mutation reached the store's leader but its result was lost during a runtime ownership change.",
    );
  const error = new EmbeddedError(
    "EMBEDDED_RUNTIME",
    "The browser operation may have completed before browser runtime ownership changed; Embedded will not execute it again.",
  );
  error.name = "ConvexEmbeddedOperationIndeterminateError";
  return error;
}

/** {@link Leaders} */
type Life =
  | { kind: "open" }
  | { kind: "ended"; error: Error }
  | { kind: "fenced"; done: Promise<void> }
  | { kind: "closed" };
