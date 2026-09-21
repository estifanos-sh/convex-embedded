import type { UserIdentity } from "convex/server";
import { record } from "../../lib/record";
import { convexToJson } from "convex/values";
import type { ConnectionFrame } from "../../runtime/connection";
import { Trace, type Span } from "../../runtime/trace";
import { StoreRecovery, type RecoveryHost } from "../recovery";
import {
  serializeError,
  type RemoteInit,
  type RuntimeIdentity,
  type SerializedError,
  type WatchPatch,
  type WorkerRequest,
  type WorkerResponse,
} from "../protocol";
import { checkObject } from "../../runtime/codec";
import type { RunnerPath, StopOnUpdate, WatchUpdateInfo } from "../../runtime/runner";
import { failed } from "../../runtime/connection";
import type { WorkerState } from "../runtime";
import { Followers } from "./followers";
import type { PeerMessage } from "./protocol";
import { BrowserCoordinationContractId, PeerOp, requestAck } from "./protocol";
import { localRunnerKey } from "./state";

export interface RunnerState {
  activeMutations: number;
  id: string;
  /** Whether the page behind this runner asked for spans. */
  observed: boolean;
  post: (response: WorkerResponse) => void;
  remoteConfigured: boolean;
  watches: Map<number, string>;
  workerId: string;
}

interface RunningMutation {
  promise: Promise<unknown>;
  reject(error: unknown): void;
}

export interface LeaderRecoveryHooks {
  closeRemoteSocket(): void;
  onDeadInstance(error: Error): void;
}

export interface LeaderTerm {
  epoch: string;
  fence: string;
}

export interface LeaderAddress {
  identity: RuntimeIdentity;
  storagePath: string;
  workerId: string;
}

interface SharedWatch {
  args: Record<string, unknown>;
  auth: UserIdentity | null | undefined;
  error: SerializedError | undefined;
  hasValue: boolean;
  name: string;
  retiring?: boolean;
  stop: StopOnUpdate;
  subscribers: Map<string, WatchSubscriber>;
  value: unknown;
}

interface WatchSubscriber {
  runner: RunnerState;
  deliveredValue?: unknown;
  hasDeliveredValue: boolean;
  pendingTimer?: ReturnType<typeof setTimeout>;
  pendingUpdate?: Extract<WorkerResponse, { op: "watch.patch" } | { op: "watch.value" }>;
  pendingValue?: unknown;
  post(message: WorkerResponse): void;
  remoteConfigured: boolean;
  watchId: number;
}

/**
 * The worker that owns the store for its scope: it answers every runner's requests on the
 * runtime, shares one watch per query across them, and keeps the followers of its term attached.
 */
export class Leader {
  readonly epoch: string;
  readonly fence: string;
  readonly identity: RuntimeIdentity;
  readonly storagePath: string;
  readonly workerId: string;
  readonly runners = new Map<string, RunnerState>();
  readonly followers = new Followers(this);
  private readonly mutations = new Map<string, RunningMutation>();
  private readonly watches = new Map<string, SharedWatch>();
  private readonly eventStop: () => void;
  private closePromise: Promise<void> | undefined;
  private deadError: Error | undefined;
  private remoteIdleStop: Promise<void> | undefined;

  constructor(
    readonly runtime: WorkerState,
    term: LeaderTerm,
    address: LeaderAddress,
  ) {
    if (!/^(0|[1-9][0-9]*)$/.test(term.fence)) {
      throw new Error("Leader requires a canonical durable leader fence.");
    }
    this.epoch = term.epoch;
    this.fence = term.fence;
    this.identity = address.identity;
    this.storagePath = address.storagePath;
    this.workerId = address.workerId;
    this.eventStop = runtime.trace.subscribe((span) => {
      if (Trace.commit(span)?.source === "local") {
        runtime.recovery?.onStoreChange(runtime.store.wal.checkpointDue());
      }
    });
    runtime.page = {
      frame: (frame) => this.frame(frame),
      observed: () => {
        for (const runner of this.runners.values()) if (runner.observed) return true;
        return false;
      },
      settled: (rejected) => {
        for (const runner of this.runners.values()) {
          if (runner.remoteConfigured) runner.post({ op: "settled", rejected });
        }
      },
      span: (span) => this.span(span),
    };
    runtime.term = { incarnation: term.epoch, leader: term.fence };
  }

  attach(runner: RunnerState): void {
    this.runners.set(runner.id, runner);
    this.snapshot(runner);
  }

  async handle(runner: RunnerState, request: WorkerRequest): Promise<void> {
    try {
      switch (request.op) {
        case "call": {
          const result = await this.call(runner, request);
          runner.post({ id: request.id, op: "result", result });
          return;
        }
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
          this.runtime.remote.auth.result(request);
          break;
        case "close":
          this.disconnect(runner);
          break;
        case "init":
          throw new Error("Convex embedded worker is already initialized.");
        case "owner":
          throw new Error("Storage ownership grants are local to the requesting page runtime.");
      }
      runner.post({ id: request.id, op: "result" });
    } catch (error) {
      runner.post({ error: serializeError(error), id: request.id, op: "result" });
    }
  }

  async handlePeerRequest(
    message: Extract<PeerMessage, { op: typeof PeerOp.Request }>,
  ): Promise<void> {
    if (message.leaderEpoch !== this.epoch || message.leaderFence !== this.fence) return;
    const key = localRunnerKey(message.fromWorkerId, message.request.runnerId);
    const runner = this.runners.get(key);
    const follower = this.followers.get(message.fromWorkerId);
    if (!runner) {
      follower?.channel.postMessage({
        leaderEpoch: this.epoch,
        leaderFence: this.fence,
        op: PeerOp.Response,
        coordinationId: BrowserCoordinationContractId,
        response: {
          error: serializeError(
            new Error("ConvexEmbeddedClient is not connected to this browser runtime leader."),
          ),
          id: message.request.id,
          op: "result",
        },
      } satisfies PeerMessage);
      return;
    }
    follower?.channel.postMessage(requestAck(this.epoch, this.fence, message.request.id));
    await this.handle(runner, message.request);
  }

  enableRecovery(hooks: LeaderRecoveryHooks): StoreRecovery {
    const host: RecoveryHost = {
      emitDegraded: (error) => this.frame(failed(error)),
      emitRemoteError: (error) => this.runtime.remote.error(error),
      closeRemoteSocket: () => hooks.closeRemoteSocket(),
      deadInstance: (error) => {
        this.runtime.abandoned = true;
        this.deadError = error;
        this.frame(failed(error));
        for (const mutation of this.mutations.values()) mutation.reject(error);
        this.mutations.clear();
        hooks.onDeadInstance(error);
      },
      walWrite: () => this.runtime.store.wal.write(),
    };
    const recovery = new StoreRecovery(host);
    this.runtime.recovery = recovery;
    return recovery;
  }

  /** The remote snapshot for a runner that configured replication. */
  snapshot(runner: RunnerState): void {
    const frame = this.runtime.remote.frame;
    if (!runner.remoteConfigured || frame === undefined) return;
    runner.post({ frame, op: "connection" });
  }

  /** Whether the runner configured replication; its shared watches follow. */
  configure(runner: RunnerState, remoteConfigured: boolean): void {
    if (runner.remoteConfigured === remoteConfigured) return;
    runner.remoteConfigured = remoteConfigured;
    let changed = false;
    for (const [watchId, key] of runner.watches) {
      const subscriber = this.watches.get(key)?.subscribers.get(`${runner.id}:${watchId}`);
      if (subscriber === undefined || subscriber.remoteConfigured === remoteConfigured) continue;
      subscriber.remoteConfigured = remoteConfigured;
      changed = true;
    }
    if (changed) this.writeRemoteScope();
    this.stopRemoteIfIdle();
  }

  // A remote stopped for idleness finishes stopping before a new runner starts it again.
  ensureRemote(remote: RemoteInit, post: (response: WorkerResponse) => void): void {
    void (this.remoteIdleStop ?? Promise.resolve())
      .then(() => this.runtime.remote.ensure(remote, false, post))
      .catch(() => undefined);
  }

  disconnect(runner: RunnerState): void {
    for (const watchId of Array.from(runner.watches.keys())) this.stopRunnerWatch(runner, watchId);
    this.runners.delete(runner.id);
    this.followers.get(runner.workerId)?.runners.delete(runner.id);
    this.stopRemoteIfIdle();
  }

  close(): Promise<void> {
    this.closePromise ??= this.shutdown();
    return this.closePromise;
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  private async shutdown(): Promise<void> {
    this.eventStop();
    this.runtime.closed = true;
    this.runtime.recovery?.dispose();
    await this.runtime.remote.close(!this.runtime.abandoned);
    for (const watch of this.watches.values()) watch.stop();
    this.watches.clear();
    this.followers.close();
    for (const stop of this.runtime.stops.values()) stop();
    this.runtime.stops.clear();
    try {
      if (!this.runtime.abandoned) await this.runtime.store.close();
    } finally {
      this.runtime.pthreads?.terminateAll();
      this.runtime.opfs.closeAll();
    }
  }

  /**
   * One port call resolved on the leader's runner by walking the path. A mutation is the one
   * path the transport says more about: its acceptance is an event, and one id runs once across
   * every runner that asks for it.
   */
  private async call(
    runner: RunnerState,
    { args, id, path }: Extract<WorkerRequest, { op: "call" }>,
  ): Promise<unknown> {
    if (this.runtime.abandoned) {
      throw (
        this.deadError ??
        new Error("embedded store instance failed repeatedly and cannot be recovered")
      );
    }
    if (path === "mutation") return this.mutation(runner, id, args);
    try {
      return await walk(this.runtime.runner, path, args);
    } catch (error) {
      if (path === "remote.identity.read") await this.runtime.remote.reset?.();
      throw error;
    }
  }

  private async mutation(
    runner: RunnerState,
    id: number,
    [name, args, options]: unknown[],
  ): Promise<unknown> {
    const mutationId = record(options)?.mutationId;
    if (typeof mutationId !== "string") {
      throw new Error("A mutation crosses the worker under its own id.");
    }
    runner.activeMutations += 1;
    try {
      let running = this.mutations.get(mutationId);
      if (running) {
        runner.post({ id, mutationId, op: "accepted" });
      } else {
        let rejectRunning!: (error: unknown) => void;
        const entry: RunningMutation = {
          promise: new Promise<unknown>((resolve, reject) => {
            rejectRunning = reject;
            const onAccepted = (accepted: string) =>
              runner.post({ id, mutationId: accepted, op: "accepted" });
            Promise.resolve(
              walk(this.runtime.runner, "mutation", [
                name,
                args,
                { ...record(options), onAccepted },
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
      this.flushRunnerWatchUpdates(runner);
    }
  }

  private openWatch(
    runner: RunnerState,
    request: Extract<WorkerRequest, { op: "watch.open" }>,
  ): void {
    this.stopRunnerWatch(runner, request.watchId);
    const key = watchKey(request.name, { ...request.args, __auth: request.auth ?? null });
    let watch = this.watches.get(key);
    if (!watch) {
      watch = {
        args: request.args,
        auth: request.auth,
        error: undefined,
        hasValue: false,
        name: request.name,
        stop: () => undefined,
        subscribers: new Map<string, WatchSubscriber>(),
        value: undefined,
      };
      watch.stop = this.startSharedWatch(watch);
      this.watches.set(key, watch);
    }
    const subscriberKey = `${runner.id}:${request.watchId}`;
    const hadRemoteSubscriber = hasRemoteSubscriber(watch.subscribers);
    const subscriber: WatchSubscriber = {
      runner,
      hasDeliveredValue: false,
      post: (response) => runner.post(response),
      remoteConfigured: runner.remoteConfigured,
      watchId: request.watchId,
    };
    watch.subscribers.set(subscriberKey, subscriber);
    if (hasRemoteSubscriber(watch.subscribers) !== hadRemoteSubscriber) this.writeRemoteScope();
    runner.watches.set(request.watchId, key);
    runner.post({ id: request.id, op: "result" });
    if (watch.hasValue) {
      queueWatchValue(subscriber, watch.value);
    } else if (watch.error) {
      runner.post({ error: watch.error, op: "watch.error", watchId: request.watchId });
    }
  }

  private stopRunnerWatch(runner: RunnerState, watchId: number): void {
    const key = runner.watches.get(watchId);
    if (!key) return;
    runner.watches.delete(watchId);
    const subscriberKey = `${runner.id}:${watchId}`;
    const watch = this.watches.get(key);
    if (!watch) return;
    const hadRemoteSubscriber = hasRemoteSubscriber(watch.subscribers);
    const subscriber = watch.subscribers.get(subscriberKey);
    clearPendingWatchUpdate(subscriber);
    watch.subscribers.delete(subscriberKey);
    if (hasRemoteSubscriber(watch.subscribers) !== hadRemoteSubscriber) this.writeRemoteScope();
    if (watch.subscribers.size) return;
    watch.retiring = hadRemoteSubscriber;
    watch.stop();
    this.watches.delete(key);
  }

  private startSharedWatch(watch: SharedWatch): StopOnUpdate {
    return this.runtime.runner.watch(
      watch.name,
      watch.args,
      (value, info) => {
        watch.error = undefined;
        watch.hasValue = true;
        watch.value = value;
        fanoutWatchValue(watch.subscribers, value, info);
      },
      (error) => {
        const serialized = serializeError(error);
        watch.error = serialized;
        watch.hasValue = false;
        watch.value = undefined;
        for (const subscriber of watch.subscribers.values()) {
          subscriber.post({
            error: serialized,
            op: "watch.error",
            watchId: subscriber.watchId,
          });
        }
      },
      {
        auth: watch.auth,
        remoteScope: () => hasRemoteSubscriber(watch.subscribers) || watch.retiring === true,
      },
    );
  }

  private flushRunnerWatchUpdates(runner: RunnerState): void {
    if (runner.activeMutations > 0) return;
    for (const [watchId, key] of runner.watches) {
      const subscriber = this.watches.get(key)?.subscribers.get(`${runner.id}:${watchId}`);
      if (!subscriber?.pendingUpdate || subscriber.pendingTimer !== undefined) continue;
      queueWatchValue(subscriber, subscriber.pendingValue);
    }
  }

  private span(span: Span): void {
    for (const runner of this.runners.values()) {
      if (runner.observed) runner.post({ op: "span", span });
    }
  }

  // Replication frames reach only clients that configured replication.
  private frame(frame: ConnectionFrame): void {
    for (const runner of this.runners.values()) {
      if (runner.remoteConfigured || frame.replication === undefined) {
        runner.post({ frame, op: "connection" });
      }
    }
  }

  private writeRemoteScope(): void {
    void this.runtime.runner.remote?.scope.write();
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

function watchKey(name: string, args: Record<string, unknown>): string {
  return JSON.stringify({
    args: convexToJson(checkObject(args)),
    context: "auth:null",
    name,
  });
}

/**
 * Resolves `path` on the runner. A receiver reached through a method takes its address from the
 * front of the arguments: `merge.field.has` with `[at]` is `merge.field(at).has()`.
 */
function walk(root: unknown, path: RunnerPath, args: unknown[]): unknown {
  let receiver: unknown = root;
  let target: unknown = root;
  for (const segment of path.split(".")) {
    if (typeof target === "function") target = Reflect.apply(target, receiver, args.splice(0, 1));
    receiver = target;
    target = record(receiver)?.[segment];
  }
  if (typeof target !== "function") {
    throw new Error(`This embedded runtime does not answer ${path}.`);
  }
  return Reflect.apply(target, receiver, args);
}

function fanoutWatchValue(
  subscribers: ReadonlyMap<string, WatchSubscriber>,
  value: unknown,
  info?: WatchUpdateInfo,
): void {
  const patches = new Map<unknown, WatchPatch | undefined>();
  for (const subscriber of subscribers.values()) {
    let patch: WatchPatch | undefined;
    if (subscriber.pendingUpdate === undefined && subscriber.hasDeliveredValue) {
      if (patches.has(subscriber.deliveredValue)) {
        patch = patches.get(subscriber.deliveredValue);
      } else {
        patch = arrayRowsPatch(subscriber.deliveredValue, value, info?.changedDocIds);
        patches.set(subscriber.deliveredValue, patch);
      }
    }
    enqueueWatchUpdate(subscriber, value, patch);
  }
}

function queueWatchValue(
  subscriber: WatchSubscriber,
  value: unknown,
  info?: WatchUpdateInfo,
): void {
  const patch =
    subscriber.pendingUpdate === undefined && subscriber.hasDeliveredValue
      ? arrayRowsPatch(subscriber.deliveredValue, value, info?.changedDocIds)
      : undefined;
  enqueueWatchUpdate(subscriber, value, patch);
}

function enqueueWatchUpdate(
  subscriber: WatchSubscriber,
  value: unknown,
  patch: WatchPatch | undefined,
): void {
  subscriber.pendingValue = value;
  subscriber.pendingUpdate =
    patch === undefined
      ? {
          op: "watch.value",
          value,
          watchId: subscriber.watchId,
        }
      : {
          op: "watch.patch",
          patch,
          watchId: subscriber.watchId,
        };
  if (subscriber.pendingTimer !== undefined) return;
  subscriber.pendingTimer = setTimeout(() => {
    if (subscriber.runner.activeMutations > 0) {
      subscriber.pendingTimer = undefined;
      return;
    }
    const update = subscriber.pendingUpdate;
    const deliveredValue = subscriber.pendingValue;
    subscriber.pendingTimer = undefined;
    subscriber.pendingUpdate = undefined;
    subscriber.pendingValue = undefined;
    if (update) {
      subscriber.post(update);
      subscriber.deliveredValue = deliveredValue;
      subscriber.hasDeliveredValue = true;
    }
  }, 0);
}

function arrayRowsPatch(
  previous: unknown,
  next: unknown,
  changedDocIds: Set<string> | undefined,
): WatchPatch | undefined {
  if (!Array.isArray(previous) || !Array.isArray(next) || previous.length !== next.length) {
    return undefined;
  }
  if (changedDocIds === undefined || changedDocIds.size === 0 || changedDocIds.size > 8) {
    return undefined;
  }
  const byId = new Map<string, { index: number; value: unknown }>();
  for (let index = 0; index < next.length; index += 1) {
    const previousId = rowId(previous[index]);
    const nextId = rowId(next[index]);
    if (previousId === undefined || previousId !== nextId) return undefined;
    if (changedDocIds.has(nextId)) byId.set(nextId, { index, value: next[index] });
  }
  if (byId.size !== changedDocIds.size) return undefined;
  return { changes: [...byId.values()], kind: "arrayRows", length: next.length };
}

function rowId(value: unknown): string | undefined {
  const id = record(value)?._id;
  return typeof id === "string" ? id : undefined;
}

function clearPendingWatchUpdate(subscriber: WatchSubscriber | undefined): void {
  if (!subscriber) return;
  if (subscriber.pendingTimer !== undefined) clearTimeout(subscriber.pendingTimer);
  subscriber.pendingTimer = undefined;
  subscriber.pendingUpdate = undefined;
  subscriber.pendingValue = undefined;
}

function hasRemoteSubscriber(subscribers: ReadonlyMap<string, WatchSubscriber>): boolean {
  for (const subscriber of subscribers.values()) {
    if (subscriber.remoteConfigured) return true;
  }
  return false;
}
