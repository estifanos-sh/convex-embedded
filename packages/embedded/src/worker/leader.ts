import { record } from "../lib/record";
import { EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import type { Span } from "../client/trace";
import { assertSameRuntimeIdentity } from "./identity";
import type { AuthSource } from "../storage/types";
import {
  deserializeError,
  serializeError,
  type RemoteInit,
  type RuntimeIdentity,
  type Term,
  type WorkerFrame,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";
import { decodeStanding, type RunnerPath } from "../client/runner";
import type { StopOnUpdate } from "../client/watch";
import type { Worker } from "./runtime";
import type { Peer } from "../browser/coordinator/peer";
import type { Message } from "../browser/coordinator/protocol";
import { Once } from "../lib/once";

/** One page's runner as the leader serves it: the local page's, or a follower's over its peer. */
export interface RunnerState {
  activeMutations: number;
  /** Aborted when the page behind the runner is gone: its calls that have not begun never run. */
  gone: AbortController;
  /** Told which of the runner's acknowledged answers had their receipts deleted. */
  confirm: (mutationIds: readonly string[]) => void;
  id: string;
  /** The token providers the page installed, in its numbers, which a new store installs again. */
  installs: Map<number, { hosted: boolean; source: boolean }>;
  /** Whether the page behind this runner asked for spans. */
  observed: boolean;
  peer?: Peer;
  post: (response: WorkerResponse) => void;
  remoteConfigured: boolean;
  /** The page's watches by the page's number, each one subscriber of the core's. */
  watches: Map<number, RunnerWatch>;
}

/** One watch a page opened, which the leader subscribes to the core as that page's. */
export interface RunnerWatch {
  args: Record<string, unknown>;
  name: string;
  /** The core's number for the token provider the watch reads as. */
  provider: number | undefined;
  stop: StopOnUpdate;
}

interface RunningMutation {
  promise: Promise<unknown>;
  reject(error: unknown): void;
}

export interface LeaderAddress {
  identity: RuntimeIdentity;
  storagePath: string;
}

type Attach = Extract<Message, { op: "attach" }>;

/**
 * The worker that owns the store for its scope: it answers every runner's requests on the
 * runtime, subscribes each page's watches to the core, which shares one watch per query across
 * them and orders their answers before the results of the writes that changed them, and keeps
 * the followers of its term attached.
 * `onDead` is told once when the store instance is abandoned.
 */
export class Leader {
  readonly identity: RuntimeIdentity;
  readonly storagePath: string;
  readonly runners = new Map<string, RunnerState>();
  private readonly mutations = new Map<string, RunningMutation>();
  /** Runners that ended while a mutation of theirs still ran: their receipts go once it settles. */
  private readonly draining = new Map<string, RunnerState>();
  /** Acknowledged answers whose receipts are still to be deleted, by owner. */
  private readonly acks = new Map<string, Set<string>>();
  /** Acknowledged answers whose delete failed: retried with the next acknowledgement. */
  private readonly failed = new Map<string, Set<string>>();
  private acking: Promise<void> | undefined;
  /** The core's number for each token provider a page installed, by runner and the page's number. */
  private readonly provided = new Map<string, number>();
  private providers = 0;
  /** The token requests a page has yet to answer, by id. */
  private readonly tokens = new Map<
    number,
    { reject(error: unknown): void; resolve(token: string | null): void; runner: RunnerState }
  >();
  private tokenRequests = 0;
  /** The runner whose page the replication session takes its tokens from, once one claimed it. */
  private owner: string | undefined;
  private readonly closing = new Once();
  private deadError: Error | undefined;
  private remoteIdleStop: Promise<void> | undefined;

  constructor(
    readonly runtime: Worker,
    readonly term: Term,
    address: LeaderAddress,
    onDead: (error: Error) => void,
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
    runtime.supervise((error) => {
      runtime.abandon();
      this.deadError = error;
      for (const mutation of this.mutations.values()) mutation.reject(error);
      this.mutations.clear();
      onDead(error);
    });
  }

  attach(runner: RunnerState): void {
    if (runner.gone.signal.aborted) runner.gone = new AbortController();
    this.runners.set(runner.id, runner);
    for (const provider of runner.installs.keys()) this.provide(runner, provider);
    this.snapshot(runner);
  }

  /** Admits a follower's runner over `peer`, or throws the refusal to send it. */
  admit(message: Attach, peer: Peer): RunnerState {
    assertSameRuntimeIdentity(message.identity, this.identity);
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
    const post = (response: WorkerResponse) =>
      peer.send({ op: "response", response, term: this.term });
    // A repeated attach arrives on the pair its first one opened (`Coordinator.attach`).
    const existing = this.runners.get(message.workerId);
    const runner: RunnerState = existing ?? {
      activeMutations: 0,
      gone: new AbortController(),
      confirm: (mutationIds) => peer.send({ mutationIds, op: "acked", term: this.term }),
      id: message.workerId,
      installs: new Map(),
      observed: false,
      peer,
      post,
      remoteConfigured: remote !== undefined,
      watches: new Map(),
    };
    if (existing) this.configure(existing, remote !== undefined);
    this.runners.set(runner.id, runner);
    peer.send({
      localConfigured: this.runtime.runner.local.configured,
      op: "attached",
      term: this.term,
    });
    this.snapshot(runner);
    if (remote !== undefined) this.ensureRemote(remote, runner.post);
    return runner;
  }

  /**
   * Answers one request of `runner`. A mutation that may be replayed under its id, because it
   * crossed a follower's pair or was `replayed` from before this term, keeps its answer as a
   * receipt of the runner's until the runner acknowledges it or ends.
   */
  async handle(runner: RunnerState, request: WorkerRequest, replayed = false): Promise<void> {
    try {
      switch (request.op) {
        case "call": {
          const call = { ...request, args: this.named(runner, request.args) };
          if (call.path === "remote.claim") {
            await this.claim(runner, call.args);
            runner.post({ id: call.id, op: "result", result: undefined });
            return;
          }
          if (call.path === "mutation" && !this.runtime.abandoned) {
            const owner = runner.peer !== undefined || replayed ? runner.id : undefined;
            const result = await this.mutation(runner, call.id, call.args, owner);
            runner.post({ id: call.id, op: "result", result });
            return;
          }
          const result = await this.call(call, runner.gone.signal);
          runner.post({ id: call.id, op: "result", result });
          return;
        }
        case "install":
          this.install(runner, request);
          break;
        case "watch.open":
          return this.openWatch(runner, request);
        case "watch.close":
          this.stopRunnerWatch(runner, request.watchId);
          break;
        case "observe":
          runner.observed = request.spans;
          break;
        case "network":
          this.runtime.remote.network.write(request.online);
          break;
        case "auth":
          this.relayed(request);
          break;
        case "close":
          this.disconnect(runner);
          break;
        case "init":
          throw new EmbeddedInvariantError("Convex embedded worker is already initialized.");
        case "owner":
          throw new EmbeddedInvariantError(
            "Storage ownership grants are local to the requesting page runtime.",
          );
      }
      runner.post({ id: request.id, op: "result" });
    } catch (error) {
      runner.post({ error: serializeError(error), id: request.id, op: "result" });
    }
  }

  /**
   * A page installed a token provider. The core numbers its own: the page's number for it is the
   * runner's, and a store opened again installs it again from what the runner holds.
   */
  private install(runner: RunnerState, request: Extract<WorkerRequest, { op: "install" }>): void {
    const { hosted, provider, replaces, source } = request;
    runner.installs.set(provider, { hosted, source });
    this.provide(runner, provider, replaces);
    if (replaces !== undefined) runner.installs.delete(replaces);
  }

  private provide(runner: RunnerState, local: number, replaces?: number): void {
    const key = `${runner.id}:${local}`;
    const install = runner.installs.get(local);
    if (this.provided.has(key) || install === undefined) return;
    const old = replaces === undefined ? undefined : this.provided.get(`${runner.id}:${replaces}`);
    if (replaces !== undefined) this.provided.delete(`${runner.id}:${replaces}`);
    this.providers += 1;
    this.provided.set(key, this.providers);
    this.runtime.store.identity.install(
      this.providers,
      install.source ? this.source(runner, local) : undefined,
      old,
      install.hosted,
    );
  }

  /** The page's provider as the core reads its tokens and reports `onChange`. */
  private source(runner: RunnerState, provider: number): AuthSource {
    return {
      token: (forceRefreshToken) =>
        new Promise<string | null>((resolve, reject) => {
          const authRequestId = ++this.tokenRequests;
          this.tokens.set(authRequestId, { reject, resolve, runner });
          runner.post({ authRequestId, forceRefreshToken, op: "auth", provider });
        }),
      change: (authenticated) => runner.post({ authenticated, op: "identity", provider }),
    };
  }

  /** A page answered a token request: with its token, its provider's failure, or `replaced`. */
  private relayed(request: Extract<WorkerRequest, { op: "auth" }>): void {
    const pending = this.tokens.get(request.authRequestId);
    if (pending === undefined) return;
    this.tokens.delete(request.authRequestId);
    if (request.replaced) {
      pending.reject(
        new EmbeddedError("EMBEDDED_REPLICATION", "The page replaced the token provider."),
      );
    } else if (request.error) pending.reject(deserializeError(request.error));
    else pending.resolve(request.token ?? null);
  }

  /** The call's options name the token provider in the page's number; the core has its own. */
  private named(runner: RunnerState, args: unknown[]): unknown[] {
    const options = record(args.at(-1));
    const provider = options?.provider;
    if (options === undefined || provider === undefined) return args;
    const core =
      typeof provider === "number" ? this.provided.get(`${runner.id}:${provider}`) : undefined;
    if (core === undefined) throw Leader.uninstalled();
    return [...args.slice(0, -1), { ...options, provider: core }];
  }

  private static uninstalled(): EmbeddedError {
    return new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "The token provider this work was made as is not installed on this runtime.",
    );
  }

  /** The remote snapshot for a runner that configured replication. */
  private snapshot(runner: RunnerState): void {
    // A page that attaches after a claim learns the session's page as one that was attached did.
    runner.post({ leader: this.term.leaderId, op: "owner", runner: this.owner });
    const frame = this.runtime.remote.frame;
    if (!runner.remoteConfigured || frame === undefined) return;
    runner.post({ frame, op: "connection" });
  }

  /**
   * Makes `runner`'s page, under its provider, the one the replication session takes its tokens
   * from, which the core negotiates, unless another page holds it with a claim this one does not
   * outrank. A page re-asserting an identity the store has left offers itself as a standby.
   */
  private async claim(runner: RunnerState, args: unknown[]): Promise<void> {
    if (!runner.remoteConfigured) return;
    const requested = decodeStanding(args[0]);
    if (requested === undefined)
      throw new EmbeddedInvariantError("A replication claim carried no standing.");
    const named = args[1];
    if (typeof named !== "number")
      throw new EmbeddedInvariantError("A replication claim carried no provider.");
    const provider = this.provided.get(`${runner.id}:${named}`);
    if (provider === undefined) throw Leader.uninstalled();
    const standing =
      requested === "held" &&
      !(await this.runtime.store.calls.stood({ kind: "provider", provider })).serves
        ? "standby"
        : requested;
    if (!(await this.runtime.remote.own(runner.post, standing, provider))) throw Leader.outranked();
    this.own(runner.id);
  }

  /** Records `owner` as the runner the session takes its tokens from, and tells every page. */
  private own(owner: string | undefined): void {
    this.owner = owner;
    for (const runner of this.runners.values())
      runner.post({ leader: this.term.leaderId, op: "owner", runner: owner });
  }

  private static outranked(): EmbeddedError {
    return new EmbeddedError(
      "EMBEDDED_REPLICATION",
      "Another page holds the replication session with a claim this one does not outrank.",
    );
  }

  /**
   * Whether the runner configured replication: its watches subscribe to the core again, asking
   * for the deployment's copy as it now does.
   */
  private configure(runner: RunnerState, remoteConfigured: boolean): void {
    if (runner.remoteConfigured === remoteConfigured) return;
    runner.remoteConfigured = remoteConfigured;
    for (const [watchId, watch] of runner.watches) {
      watch.stop();
      watch.stop = this.subscribe(runner, watchId, watch);
    }
    if (!remoteConfigured) this.succeed(runner);
    this.stopRemoteIfIdle();
  }

  /**
   * `holder` stopped replicating or left: when its page held the session, another replicating
   * page takes it as a standby any page's claim outranks, and `holder`'s standing goes with it.
   */
  private succeed(holder: RunnerState): void {
    const next = [...this.runners.values()].find(
      (other) => other !== holder && other.remoteConfigured,
    );
    if (this.runtime.remote.handOff(holder.post, next?.post)) this.own(next?.id);
  }

  // A remote stopped for idleness finishes stopping before a new runner starts it again.
  ensureRemote(remote: RemoteInit, post: (response: WorkerResponse) => void): void {
    void (this.remoteIdleStop ?? Promise.resolve())
      .then(() => this.runtime.remote.ensure(remote, post))
      .catch(() => undefined);
  }

  disconnect(runner: RunnerState): void {
    for (const watchId of Array.from(runner.watches.keys())) this.stopRunnerWatch(runner, watchId);
    for (const local of runner.installs.keys()) {
      const key = `${runner.id}:${local}`;
      const core = this.provided.get(key);
      this.provided.delete(key);
      if (core !== undefined) this.runtime.store.identity.retire(core);
    }
    for (const [id, pending] of this.tokens) {
      if (pending.runner !== runner) continue;
      this.tokens.delete(id);
      pending.reject(new EmbeddedError("EMBEDDED_REPLICATION", "The page of the provider left."));
    }
    this.runners.delete(runner.id);
    runner.gone.abort();
    this.succeed(runner);
    runner.peer?.close();
    this.stopRemoteIfIdle();
    if (runner.activeMutations > 0) this.draining.set(runner.id, runner);
    else this.release(runner.id);
  }

  /**
   * Deletes the receipts of answers `owner` handed its page, and confirms them to its runner. An
   * owner acknowledges an answer again under each term until it is confirmed, so an id may repeat.
   */
  acknowledge(owner: string, mutationIds: Iterable<string>): void {
    for (const [held, ids] of this.failed) hold(this.acks, held, ids);
    this.failed.clear();
    hold(this.acks, owner, mutationIds);
    this.acking ??= this.deleteAcknowledged();
  }

  /**
   * Deletes the receipts of a worker that ended, which can replay none of them; one this leader
   * still serves, or whose mutations still run, is released when it disconnects or they settle.
   */
  release(owner: string): void {
    if (this.runners.has(owner) || this.draining.has(owner) || this.runtime.abandoned) return;
    void this.runtime.store.mutation.receipt.clear(owner).catch(() => undefined);
  }

  // One store job at a time: the answers acknowledged while it runs are deleted by the next.
  private async deleteAcknowledged(): Promise<void> {
    for (const [owner, ids] of this.acks) {
      this.acks.delete(owner);
      if (this.runtime.abandoned) continue;
      const mutationIds = [...ids];
      try {
        await this.runtime.store.mutation.receipt.delete(owner, mutationIds);
      } catch {
        hold(this.failed, owner, mutationIds);
        continue;
      }
      this.runners.get(owner)?.confirm(mutationIds);
    }
    this.acking = undefined;
  }

  close(): Promise<void> {
    return this.closing.run(() => this.shutdown());
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  private async shutdown(): Promise<void> {
    for (const pending of this.tokens.values())
      pending.reject(new EmbeddedError("EMBEDDED_REPLICATION", "Remote replication closed."));
    this.tokens.clear();
    for (const runner of this.runners.values()) {
      for (const watch of runner.watches.values()) watch.stop();
      runner.watches.clear();
      runner.peer?.close();
    }
    this.runners.clear();
    await this.runtime.close();
  }

  private async call(
    { args: given, path }: Extract<WorkerRequest, { op: "call" }>,
    gone: AbortSignal,
  ): Promise<unknown> {
    const args = abandonable(path, given, gone);
    if (this.runtime.abandoned) {
      throw (
        this.deadError ??
        new EmbeddedError(
          "EMBEDDED_STORAGE",
          "embedded store instance failed repeatedly and cannot be recovered",
        )
      );
    }
    return await walk(this.runtime.runner, path, args);
  }

  private async mutation(
    runner: RunnerState,
    id: number,
    [name, args, options]: unknown[],
    owner: string | undefined,
  ): Promise<unknown> {
    const mutationId = record(options)?.mutationId;
    if (typeof mutationId !== "string") {
      throw new EmbeddedInvariantError("A mutation crosses the worker under its own id.");
    }
    runner.activeMutations += 1;
    try {
      let running = this.mutations.get(mutationId);
      if (running === undefined) {
        let rejectRunning!: (error: unknown) => void;
        const entry: RunningMutation = {
          promise: new Promise<unknown>((resolve, reject) => {
            rejectRunning = reject;
            Promise.resolve(
              walk(this.runtime.runner, "mutation", [
                name,
                args,
                { ...record(options), receipt: owner },
              ]),
            ).then(resolve, reject);
          }),
          reject: (error) => rejectRunning(error),
        };
        entry.promise
          .catch(() => undefined)
          .finally(() => {
            if (this.mutations.get(mutationId) === entry) this.mutations.delete(mutationId);
          });
        running = entry;
        this.mutations.set(mutationId, running);
      }
      return await running.promise;
    } finally {
      runner.activeMutations -= 1;
      if (runner.activeMutations === 0 && this.draining.get(runner.id) === runner) {
        this.draining.delete(runner.id);
        this.release(runner.id);
      }
    }
  }

  private openWatch(
    runner: RunnerState,
    request: Extract<WorkerRequest, { op: "watch.open" }>,
  ): void {
    this.stopRunnerWatch(runner, request.watchId);
    const provider =
      request.provider === undefined
        ? undefined
        : this.provided.get(`${runner.id}:${request.provider}`);
    if (request.provider !== undefined && provider === undefined) throw Leader.uninstalled();
    const watch: RunnerWatch = {
      args: request.args,
      name: request.name,
      provider,
      stop: () => undefined,
    };
    runner.watches.set(request.watchId, watch);
    runner.post({ id: request.id, op: "result" });
    watch.stop = this.subscribe(runner, request.watchId, watch);
  }

  /**
   * Subscribes the page's watch to the core, which hands it every answer in the order it
   * released them: whole when the page holds none, else as the edits from the one it holds.
   */
  private subscribe(runner: RunnerState, watchId: number, watch: RunnerWatch): StopOnUpdate {
    return this.runtime.runner.watch(
      watch.name,
      watch.args,
      (value, info) =>
        runner.post(
          info?.patch === undefined
            ? { op: "watch.value", value, watchId }
            : { op: "watch.patch", patch: info.patch, watchId },
        ),
      (error) => runner.post({ error: serializeError(error), op: "watch.error", watchId }),
      {
        ...(watch.provider === undefined ? {} : { provider: watch.provider }),
        hosted: runner.remoteConfigured,
      },
    );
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

  // Replication frames reach only clients that configured replication.
  private frame(frame: WorkerFrame): void {
    for (const runner of this.runners.values()) {
      if (runner.remoteConfigured || frame.replication === undefined)
        runner.post({ frame, op: "connection" });
    }
  }

  private stopRemoteIfIdle(): void {
    for (const runner of this.runners.values()) if (runner.remoteConfigured) return;
    if (this.remoteIdleStop !== undefined) return;
    if (!this.runtime.remote.active) return;
    const stopping = this.runtime.remote.close().catch(() => undefined);
    this.remoteIdleStop = stopping;
    void stopping.finally(() => {
      if (this.remoteIdleStop === stopping) this.remoteIdleStop = undefined;
    });
  }
}

function hold(held: Map<string, Set<string>>, owner: string, mutationIds: Iterable<string>): void {
  let ids = held.get(owner);
  if (ids === undefined) {
    ids = new Set();
    held.set(owner, ids);
  }
  for (const id of mutationIds) ids.add(id);
}

/** Calls the receiver `path` names on the runner. */
/**
 * The arguments of a call that has not begun, with the signal that ends it when its page is gone:
 * the options a query, action or devtools read carries last. A mutation takes none, for a
 * write the app made runs and commits with its answer dropped.
 */
function abandonable(path: RunnerPath, args: unknown[], signal: AbortSignal): unknown[] {
  if (path !== "query" && path !== "action" && path !== "rows.read") return args;
  const options = record(args.at(-1));
  return options === undefined ? args : [...args.slice(0, -1), { ...options, signal }];
}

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
