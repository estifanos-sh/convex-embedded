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
import type { RunnerPath } from "../client/runner";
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
  /**
   * The core's number for the page's token provider, once this leader's store numbered it: every
   * call and watch of the page is made as it.
   */
  provider?: Promise<number>;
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
 * runtime as the token provider the core numbered for its page, subscribes each page's watches to
 * the core, which shares one watch per query across them and orders their answers before the
 * results of the writes that changed them, relays the token reads the core asks of each page, and
 * keeps the followers of its term attached.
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
  private readonly closing = new Once();
  private deadError: Error | undefined;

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
    runtime.store.identity.held((provider) =>
      this.own(provider === undefined ? undefined : this.providers.get(provider)?.id),
    );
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
    this.arrive(runner);
    this.snapshot(runner);
  }

  /** The page of `runner` arrived: the core numbers its provider. */
  private arrive(runner: RunnerState): void {
    const provider = this.runtime.store.identity.arrive(runner.remoteConfigured);
    runner.provider = provider;
    void provider.then(
      (provider) => this.providers.set(provider, runner),
      () => undefined,
    );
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
      observed: false,
      peer,
      post,
      remoteConfigured: remote !== undefined,
      watches: new Map(),
    };
    this.runners.set(runner.id, runner);
    if (existing === undefined) this.arrive(runner);
    peer.send({
      localConfigured: this.runtime.runner.local.configured,
      op: "attached",
      term: this.term,
    });
    this.snapshot(runner);
    if (remote !== undefined) this.ensureRemote(remote);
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
          const call = { ...request, args: await this.madeAs(runner, request.path, request.args) };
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
          await this.runtime.store.identity.set(
            await this.provider(runner),
            request.source ? this.source(runner) : undefined,
            request.fresh,
          );
          break;
        case "watch.open":
          return await this.openWatch(runner, request);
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

  /** The core's number for the provider of `runner`'s page. */
  private provider(runner: RunnerState): Promise<number> {
    if (runner.provider === undefined)
      throw new EmbeddedInvariantError("A page's runner asked before it attached.");
    return runner.provider;
  }

  /** The page's provider as the core reads its tokens and reports `onChange`. */
  private source(runner: RunnerState): AuthSource {
    return {
      token: (forceRefreshToken) =>
        new Promise<string | null>((resolve, reject) => {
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

  /** A call's arguments, its options last made as the provider of its page. */
  private async madeAs(runner: RunnerState, path: RunnerPath, args: unknown[]): Promise<unknown[]> {
    if (!MADE_AS.has(path)) return args;
    return [
      ...args.slice(0, -1),
      { ...record(args.at(-1)), provider: await this.provider(runner) },
    ];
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

  ensureRemote(remote: RemoteInit): void {
    void Promise.resolve()
      .then(() => this.runtime.remote.ensure(remote))
      .catch(() => undefined);
  }

  disconnect(runner: RunnerState): void {
    for (const watchId of Array.from(runner.watches.keys())) this.stopRunnerWatch(runner, watchId);
    void runner.provider?.then(
      (provider) => {
        this.providers.delete(provider);
        this.runtime.store.identity.retire(provider);
      },
      () => undefined,
    );
    runner.provider = undefined;
    for (const [id, pending] of this.tokens) {
      if (pending.runner !== runner) continue;
      this.tokens.delete(id);
      pending.reject(new EmbeddedError("EMBEDDED_REPLICATION", "The page of the provider left."));
    }
    this.runners.delete(runner.id);
    runner.gone.abort();
    runner.peer?.close();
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

  private async openWatch(
    runner: RunnerState,
    request: Extract<WorkerRequest, { op: "watch.open" }>,
  ): Promise<void> {
    this.stopRunnerWatch(runner, request.watchId);
    const watch: RunnerWatch = { args: request.args, name: request.name, stop: () => undefined };
    runner.watches.set(request.watchId, watch);
    const provider = await this.provider(runner);
    runner.post({ id: request.id, op: "result" });
    if (runner.watches.get(request.watchId) !== watch) return;
    watch.stop = this.runtime.runner.watch(
      watch.name,
      watch.args,
      (value, info) =>
        runner.post(
          info?.patch === undefined
            ? { op: "watch.value", value, watchId: request.watchId }
            : { op: "watch.patch", patch: info.patch, watchId: request.watchId },
        ),
      (error) =>
        runner.post({ error: serializeError(error), op: "watch.error", watchId: request.watchId }),
      { hosted: runner.remoteConfigured, provider },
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
}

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
