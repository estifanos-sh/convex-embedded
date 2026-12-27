import { record } from "../lib/record";
import { EmbeddedError, EmbeddedInvariantError, IndeterminateMutationError } from "../lib/error";
import type { Span } from "../client/trace";
import { ensureSameRuntimeIdentity } from "./identity";
import type { AuthSource } from "../storage/types";
import type { Carried, Fate, Sourced } from "../storage/call";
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
import type {
  Carried as CarriedLaw,
  Judge,
  Leader as LeaderLaw,
  Leave,
  Receipt,
  Request,
  Runner,
  Superseded,
  Term as TermLaw,
} from "../../../../docs/spec/runtime/tabs.yaml";
import type { Leaders } from "../../../../docs/spec/storage/lifecycle.yaml";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";
import type {
  Dialed,
  Relayed,
  Reports,
  Signed,
  Traced,
} from "../../../../docs/spec/runtime/client.yaml";
import type { Transition as TransitionLaw } from "../../../../docs/spec/queries/watches.yaml";
import type { Replays } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Superseded} {@link Runner} */
type Attachment =
  | { kind: "unattached"; gone: AbortController }
  | { kind: "asked"; queued: Array<() => void>; gone: AbortController }
  | { kind: "attached"; provider: number; gone: AbortController }
  | { kind: "gone"; gone: AbortController };

/** {@link Runner} */
export interface RunnerState {
  readonly id: string;
  readonly client: string;
  readonly generation: number;
  attach: Attachment;
  /** {@link Traced} */
  observed: boolean;
  /** {@link Shown} */
  hidden: boolean;
  // docs/spec/runtime/kernel.yaml, Acked
  landed?: number;
  peer?: Peer;
  post: (response: WorkerResponse) => void;
  /** {@link Dialed} */
  remote: RemoteInit | undefined;
  /** {@link Relayed} */
  watches: Map<number, RunnerWatch>;
  /** {@link Relayed} {@link TransitionLaw} */
  landing: Map<Transition, WatchAnswer[]>;
  /** {@link Relayed} {@link TransitionLaw} */
  framing: Map<Transition, WorkerResponse[]>;
  /** {@link Reports} */
  observers: Record<Report, Observer>;
}

/** {@link Reports} {@link Observed} */
export type Observer = "off" | "begun" | "told";

/** {@link Relayed} */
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

/** {@link Relayed} {@link Judge} */
export class Leader {
  readonly identity: RuntimeIdentity;
  readonly storagePath: string;
  readonly runners = new Map<string, RunnerState>();
  private readonly clients = new Map<string, RunnerState>();
  /** {@link Relayed} */
  private readonly providers = new Map<number, RunnerState>();
  /** {@link Signed} */
  private readonly tokens = new Map<
    number,
    { reject(error: unknown): void; resolve(token: string | null): void; runner: RunnerState }
  >();
  private tokenRequests = 0;
  /** {@link Relayed} */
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

  /** {@link Receipt} {@link Superseded} {@link Shown} */
  async attach(
    runner: RunnerState,
    held: readonly Held[],
    attach: { carries: boolean; held: boolean; reset: boolean },
    attached: () => void = () => undefined,
  ): Promise<void> {
    const gone = runner.attach.kind === "gone" ? new AbortController() : runner.attach.gone;
    const asked: Attachment = { kind: "asked", queued: [], gone };
    runner.attach = asked;
    this.runners.set(runner.id, runner);
    let answer: { provider: number; fates: Fate[] };
    try {
      if (runner.remote !== undefined) await this.dial(runner.remote);
      answer = await this.runtime.store.scope.attach(runner.id, {
        client: runner.client,
        generation: runner.generation,
        hosted: runner.remote !== undefined,
        ...attach,
        ...(runner.landed === undefined ? {} : { landed: runner.landed }),
        carried: held.map(({ request, sent }) => ({
          ...carry(request, sent),
          owner: runner.client,
        })),
      });
    } catch (error) {
      if (this.runners.get(runner.id) === runner) this.runners.delete(runner.id);
      runner.attach = { kind: "unattached", gone };
      throw error;
    }
    const { provider, fates } = answer;
    if (this.runners.get(runner.id) !== runner || runner.attach !== asked) {
      this.runtime.store.scope.gone(runner.id, provider);
      return;
    }
    const older = this.clients.get(runner.client);
    this.clients.set(runner.client, runner);
    if (older !== undefined && older !== runner) {
      if (older.attach.kind === "asked")
        older.attach = { kind: "unattached", gone: older.attach.gone };
      this.disconnect(older);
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

  /** {@link LeaderLaw} {@link Runner} */
  admit(message: Attach, peer: Peer): RunnerState {
    ensureSameRuntimeIdentity(message.identity, this.identity);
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
    return {
      client: message.client,
      generation: message.generation,
      attach: { kind: "unattached", gone: new AbortController() },
      hidden: message.hidden,
      ...(message.landed === undefined ? {} : { landed: message.landed }),
      id: message.workerId,
      observed: false,
      peer,
      post: (response) => peer.send({ op: "response", response, term: this.term }),
      remote,
      landing: new Map(),
      framing: new Map(),
      watches: new Map(),
      observers: { peers: "off", keys: "off" },
    };
  }

  /** {@link Relayed} */
  handle(runner: RunnerState, request: WorkerRequest): void {
    if (runner.attach.kind === "asked") runner.attach.queued.push(() => this.run(runner, request));
    else this.run(runner, request);
  }

  // docs/spec/runtime/kernel.yaml, Acked
  applied(id: string, landed: number): void {
    const runner = this.runners.get(id);
    if (runner === undefined) return;
    runner.landed = landed;
    if (runner.attach.kind === "attached")
      this.runtime.store.identity.applied(runner.attach.provider, landed);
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

  /** {@link Relayed} {@link TransitionLaw} */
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
            request.source === "none" ? undefined : this.source(runner, request.source),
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
        case "applied":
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

  /** {@link Relayed} */
  private provider(runner: RunnerState): number {
    if (runner.attach.kind !== "attached")
      throw new EmbeddedInvariantError("A page's runner asked before it attached.");
    return runner.attach.provider;
  }

  /** {@link Signed} */
  private source(runner: RunnerState, sourced: Exclude<Sourced, "none">): AuthSource {
    return {
      sourced: () => sourced,
      token: (forceRefreshToken) =>
        new Promise<string | null>((resolve, reject) => {
          if (runner.attach.gone.signal.aborted) return reject(left());
          const authRequestId = ++this.tokenRequests;
          this.tokens.set(authRequestId, { reject, resolve, runner });
          runner.post({ authRequestId, forceRefreshToken, op: "auth" });
        }),
      take: () => undefined,
      change: (reported) => runner.post({ op: "identity", reported }),
    };
  }

  /** {@link Signed} */
  private relayed(request: Extract<WorkerRequest, { op: "auth" }>): void {
    const pending = this.tokens.get(request.authRequestId);
    if (pending === undefined) return;
    this.tokens.delete(request.authRequestId);
    if (request.error) pending.reject(deserializeError(request.error));
    else pending.resolve(request.token ?? null);
  }

  /** {@link Receipt} */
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
    if (path === "report" && (args[0] === "peers" || args[0] === "keys"))
      runner.observers[args[0]] = args[1] === true ? "begun" : "off";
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

  /** {@link Relayed} */
  private snapshot(runner: RunnerState): void {
    // docs/spec/runtime/client.yaml, Relayed
    runner.post({ op: "owner", runner: this.owner });
    const frame = this.runtime.remote.frame;
    if (runner.remote === undefined || frame === undefined) return;
    runner.post({ frame, op: "connection" });
  }

  /** {@link Relayed} */
  private own(owner: string | undefined): void {
    if (owner === this.owner) return;
    this.owner = owner;
    for (const runner of this.runners.values()) runner.post({ op: "owner", runner: owner });
  }

  /** {@link Dialed} */
  private async dial(remote: RemoteInit): Promise<void> {
    if (remote.offline === true) this.runtime.remote.network.write(false);
    await this.runtime.remote.ensure(remote);
  }

  /** {@link Leave} */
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
    for (const report of ["peers", "keys"] as const)
      if (runner.observers[report] !== "off") {
        runner.observers[report] = "off";
        void this.runtime.runner.report(report, false).catch(() => undefined);
      }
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
    if (!this.runtime.abandoned) this.runtime.store.scope.ended(client);
  }

  /** {@link Receipt} */
  acknowledge(worker: string, mutationIds: readonly string[]): void {
    const runner = this.runners.get(worker);
    if (runner !== undefined) this.took(runner, mutationIds);
  }

  private took(runner: RunnerState, mutationIds: readonly string[]): void {
    if (!this.runtime.abandoned) this.runtime.store.scope.ack(runner.client, mutationIds);
  }

  /** {@link Receipt} {@link CarriedLaw} */
  keep(worker: string, mutationIds: readonly string[], client?: string): void {
    const runner = this.runners.get(worker);
    if (runner === undefined) return;
    if (client !== undefined && mutationIds.length === 0) this.lost(client);
    else if (!this.runtime.abandoned)
      this.runtime.store.scope.keep(client ?? runner.client, mutationIds);
  }

  /** {@link TermLaw} */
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

  /** {@link Relayed} */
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
        { hosted: runner.remote !== undefined, patched: true, provider },
      ),
    });
  }

  /** {@link Relayed} {@link TransitionLaw} */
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

  /** {@link Relayed} {@link TransitionLaw} */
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
      const { landed } = transition;
      // docs/spec/runtime/kernel.yaml, Acked
      if (
        landed !== undefined &&
        !frames.some(
          (frame) => (frame.op === "landed" || frame.op === "watches") && frame.landed === landed,
        )
      )
        frames.unshift({ landed, op: "landed" });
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

  /** {@link Relayed} {@link Logs} */
  private frame({ logs, ...frame }: WorkerFrame): void {
    for (const { provider, logged } of logs ?? []) {
      const runner = provider === undefined ? undefined : this.providers.get(provider);
      runner?.post({ frame: { ...frame, logs: [{ logged }] }, op: "connection" });
    }
    if (logs !== undefined) return;
    if (frame.peers !== undefined) {
      const whole = frame.peers.report.kind === "whole";
      for (const { observers, post } of this.runners.values()) {
        // docs/spec/sync/peers.yaml, Observed
        if (whole && observers.peers === "begun") observers.peers = "told";
        if (observers.peers === "told") post({ frame, op: "connection" });
      }
      return;
    }
    if (frame.keys !== undefined) {
      for (const { observers, post } of this.runners.values())
        if (observers.keys !== "off") post({ frame, op: "connection" });
      return;
    }
    for (const runner of this.runners.values()) {
      if (runner.remote !== undefined || frame.replication === undefined)
        runner.post({ frame, op: "connection" });
    }
  }
}

/** {@link Judge} {@link Replays} */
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
    // docs/spec/runtime/client.yaml, Signed
    case "auth":
      return { kind: "unsafe", sent };
    default:
      return { kind: "safe", sent };
  }
}

/** {@link Relayed} {@link TransitionLaw} */
const SETTLED: ReadonlySet<RunnerPath> = new Set<RunnerPath>(["query", "mutation", "action"]);

/** {@link Relayed} */
const MADE_AS: ReadonlySet<RunnerPath> = new Set<RunnerPath>([
  "query",
  "mutation",
  "action",
  "rows.read",
  "rows.write",
  "rows.delete",
  "rows.clear",
]);

/** {@link Request} */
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
