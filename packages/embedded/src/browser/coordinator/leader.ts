import type { UserIdentity } from "convex/server";
import { record } from "../../lib/record";
import { convexToJson } from "convex/values";
import type { ConnectionFrame } from "../../runtime/connection";
import { Trace, type Span } from "../../runtime/trace";
import { StoreRecovery, type RecoveryHost } from "../recovery";
import { assertSameRuntimeIdentity, RuntimeIdentityMismatchError } from "../identity";
import {
  serializeError,
  type RuntimeIdentity,
  type SerializedError,
  type WatchPatch,
  type WorkerRequest,
  type WorkerResponse,
} from "../protocol";
import { checkObject } from "../../runtime/codec";
import type { RunnerPath, StopOnUpdate, WatchUpdateInfo } from "../../runtime/runner";
import { remoteConfigKey } from "../remote";
import { failed } from "../../runtime/connection";
import type { WorkerState } from "../runtime";
import type { BroadcastChannelLike, PeerMessage } from "./protocol";
import {
  AttachRejection,
  BrowserCoordinationContractId,
  PeerOp,
  RejectCode,
  requestAck,
  workerChannelName,
} from "./protocol";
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

export interface FollowerHandle {
  channel: BroadcastChannelLike;
  runners: Set<string>;
  monitorStarted: boolean;
  workerId: string;
}

export interface LeaderState {
  runners: Map<string, RunnerState>;
  deadError?: Error;
  eventStop?: () => void;
  followers: Map<string, FollowerHandle>;
  identity: RuntimeIdentity;
  leaderEpoch: string;
  leaderFence: string;
  mutations: Map<string, RunningMutation>;
  remoteIdleStop?: Promise<void>;
  runtime: WorkerState;
  scope: string;
  storagePath: string;
  watches: Map<string, SharedWatch>;
}

export type LeaderRunner = RunnerState;
export type RemoteFollower = FollowerHandle;

export class LeaderRuntime {
  private closePromise: Promise<void> | undefined;
  private readonly state: LeaderState;

  constructor(options: {
    epoch: string;
    fence: string;
    identity: LeaderState["identity"];
    runtime: WorkerState;
    scope: string;
    storagePath: string;
  }) {
    this.state = createLeaderState({
      identity: options.identity,
      leaderEpoch: options.epoch,
      leaderFence: assertLeaderFence(options.fence),
      runtime: options.runtime,
      scope: options.scope,
      storagePath: options.storagePath,
    });
  }

  get epoch(): string {
    return this.state.leaderEpoch;
  }

  get fence(): string {
    return this.state.leaderFence;
  }

  get identity(): LeaderState["identity"] {
    return this.state.identity;
  }

  addLocalRunner(runner: LeaderRunner): void {
    this.state.runners.set(runner.id, runner);
    postRemoteSnapshot(this.state, runner);
  }

  attachFollower(
    message: Extract<PeerMessage, { op: typeof PeerOp.Attach }>,
    openChannel: (name: string) => BroadcastChannelLike,
    monitor: (follower: RemoteFollower) => void,
    leaderId: string,
  ): void {
    attachFollower(this.state, message, openChannel, monitor);
    const follower = this.state.followers.get(message.workerId);
    follower?.channel.postMessage({
      leaderEpoch: this.epoch,
      leaderFence: this.fence,
      leaderId,
      localConfigured: this.state.runtime.runner.local.configured,
      op: PeerOp.Attached,
      coordinationId: BrowserCoordinationContractId,
    } satisfies PeerMessage);
    const runner = this.state.runners.get(localRunnerKey(message.workerId, message.runnerId));
    if (runner) postRemoteSnapshot(this.state, runner);
  }

  followerDelete(workerId: string): void {
    followerDelete(this.state, workerId);
  }

  async handle(runner: LeaderRunner, request: WorkerRequest): Promise<void> {
    const leader = this.state;
    try {
      switch (request.op) {
        case "call": {
          const result = await this.call(runner, request);
          runner.post({ id: request.id, op: "result", result });
          return;
        }
        case "watch.open":
          return openWatch(leader, runner, request);
        case "watch.close":
          stopRunnerWatch(leader, runner, request.watchId);
          break;
        case "observe":
          runner.observed = request.spans;
          break;
        case "network":
          leader.runtime.remote.network.write(request.online);
          break;
        case "auth":
          leader.runtime.remote.auth.result(request);
          break;
        case "close":
          disconnectRunner(leader, runner);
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

  /**
   * One port call resolved on the leader's runner by walking the path. A mutation is the one
   * path the transport says more about: its acceptance is an event, and one id runs once across
   * every runner that asks for it.
   */
  private async call(
    runner: RunnerState,
    { args, id, path }: Extract<WorkerRequest, { op: "call" }>,
  ): Promise<unknown> {
    const leader = this.state;
    if (leader.runtime.abandoned) throw abandonedInstanceError(leader);
    if (path === "mutation") return runMutation(leader, runner, id, args);
    try {
      return await walk(leader.runtime.runner, path, args);
    } catch (error) {
      if (path === "remote.identity.read") await leader.runtime.remote.reset?.();
      throw error;
    }
  }

  enableRecovery(hooks: LeaderRecoveryHooks): StoreRecovery {
    const host: RecoveryHost = {
      emitDegraded: (error) => postFrame(this.state, failed(error)),
      emitRemoteError: (error) => this.state.runtime.remote.error(error),
      closeRemoteSocket: () => hooks.closeRemoteSocket(),
      deadInstance: (error) => {
        this.state.runtime.abandoned = true;
        this.state.deadError = error;
        postFrame(this.state, failed(error));
        for (const mutation of this.state.mutations.values()) mutation.reject(error);
        this.state.mutations.clear();
        hooks.onDeadInstance(error);
      },
      walWrite: () => this.state.runtime.store.wal.write(),
    };
    const recovery = new StoreRecovery(host);
    this.state.runtime.recovery = recovery;
    return recovery;
  }

  async handlePeerRequest(
    message: Extract<PeerMessage, { op: typeof PeerOp.Request }>,
  ): Promise<void> {
    const leader = this.state;
    if (message.leaderEpoch !== leader.leaderEpoch || message.leaderFence !== leader.leaderFence) {
      return;
    }
    const key = localRunnerKey(message.fromWorkerId, message.request.runnerId);
    const runner = leader.runners.get(key);
    if (!runner) {
      const follower = leader.followers.get(message.fromWorkerId);
      follower?.channel.postMessage({
        leaderEpoch: leader.leaderEpoch,
        leaderFence: leader.leaderFence,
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
    leader.followers
      .get(message.fromWorkerId)
      ?.channel.postMessage(requestAck(leader.leaderEpoch, leader.leaderFence, message.request.id));
    await this.handle(runner, message.request);
  }

  close(): Promise<void> {
    this.closePromise ??= closeLeader(this.state);
    return this.closePromise;
  }
}

function assertLeaderFence(fence: string): string {
  if (!/^(0|[1-9][0-9]*)$/.test(fence)) {
    throw new Error("LeaderRuntime requires a canonical durable leader fence.");
  }
  return fence;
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

export function createLeaderState(options: {
  identity: LeaderState["identity"];
  leaderEpoch: string;
  leaderFence: string;
  runtime: WorkerState;
  scope: string;
  storagePath: string;
}): LeaderState {
  const state: LeaderState = {
    runners: new Map(),
    followers: new Map(),
    identity: options.identity,
    leaderEpoch: options.leaderEpoch,
    leaderFence: options.leaderFence,
    mutations: new Map(),
    runtime: options.runtime,
    scope: options.scope,
    storagePath: options.storagePath,
    watches: new Map(),
  };
  state.eventStop = options.runtime.trace.subscribe((span) => {
    if (Trace.commit(span)?.source === "local") {
      options.runtime.recovery?.onStoreChange(options.runtime.store.wal.checkpointDue());
    }
  });
  options.runtime.page = {
    frame: (frame) => postFrame(state, frame),
    observed: () => {
      for (const runner of state.runners.values()) if (runner.observed) return true;
      return false;
    },
    settled: (rejected) => {
      for (const runner of state.runners.values()) {
        if (runner.remoteConfigured) runner.post({ op: "settled", rejected });
      }
    },
    span: (span) => postSpan(state, span),
  };
  options.runtime.term = { incarnation: options.leaderEpoch, leader: options.leaderFence };
  return state;
}

function abandonedInstanceError(leader: LeaderState): Error {
  return (
    leader.deadError ??
    new Error("embedded store instance failed repeatedly and cannot be recovered")
  );
}

export function attachFollower(
  leader: LeaderState,
  message: Extract<PeerMessage, { op: typeof PeerOp.Attach }>,
  openChannel: (name: string) => BroadcastChannelLike,
  monitor: (follower: FollowerHandle) => void,
) {
  const channel = openChannel(workerChannelName(message.scope, message.workerId));
  try {
    try {
      if (
        message.leaderFence !== leader.leaderFence ||
        message.leaderEpoch !== leader.leaderEpoch
      ) {
        throw new AttachRejection(
          RejectCode.Internal,
          "ConvexEmbeddedClient attempted to attach through a stale browser leader term.",
        );
      }
      assertSameRuntimeIdentity(message.identity, leader.identity);
    } catch (error) {
      if (error instanceof RuntimeIdentityMismatchError) {
        throw new AttachRejection(RejectCode.DeploymentMismatch, error.message, error.name);
      }
      throw new AttachRejection(
        RejectCode.IdentityMismatch,
        error instanceof Error ? error.message : String(error),
      );
    }
    if (message.storagePath !== leader.storagePath) {
      throw new AttachRejection(
        RejectCode.StoragePathMismatch,
        "ConvexEmbeddedClient cannot attach to a runtime with a different storage path.",
      );
    }
    const remote = message.remote;
    if (remote !== undefined) {
      const key = remoteConfigKey(remote);
      if (leader.runtime.remote.key !== undefined && leader.runtime.remote.key !== key) {
        throw new AttachRejection(
          RejectCode.RemoteMismatch,
          "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
        );
      }
      leader.runtime.remote.key ??= key;
    }
    const key = localRunnerKey(message.workerId, message.runnerId);
    const existingFollower = leader.followers.get(message.workerId);
    const follower =
      existingFollower ??
      ({
        channel,
        runners: new Set(),
        monitorStarted: false,
        workerId: message.workerId,
      } satisfies FollowerHandle);
    if (existingFollower) {
      channel.close();
    } else {
      leader.followers.set(message.workerId, follower);
    }
    const post = (response: WorkerResponse) =>
      follower.channel.postMessage({
        leaderEpoch: leader.leaderEpoch,
        leaderFence: leader.leaderFence,
        op: PeerOp.Response,
        coordinationId: BrowserCoordinationContractId,
        response,
      } satisfies PeerMessage);
    follower.runners.add(key);
    const existing = leader.runners.get(key);
    if (existing) {
      existing.post = post;
      updateClientRemoteConfigured(leader, existing, remote !== undefined);
    } else {
      leader.runners.set(key, {
        activeMutations: 0,
        id: key,
        observed: false,
        post,
        remoteConfigured: remote !== undefined,
        watches: new Map(),
        workerId: message.workerId,
      });
    }
    if (!follower.monitorStarted) {
      follower.monitorStarted = true;
      monitor(follower);
    }
    if (remote !== undefined) {
      void (leader.remoteIdleStop ?? Promise.resolve())
        .then(() => leader.runtime.remote.ensure(remote, false, post))
        .catch(() => undefined);
    }
  } catch (error) {
    channel.postMessage({
      code: error instanceof AttachRejection ? error.code : RejectCode.Internal,
      error: serializeError(error),
      leaderEpoch: leader.leaderEpoch,
      leaderFence: leader.leaderFence,
      op: PeerOp.Rejected,
      coordinationId: BrowserCoordinationContractId,
    } satisfies PeerMessage);
    channel.close();
  }
}

export function followerDelete(leader: LeaderState, workerId: string): void {
  const follower = leader.followers.get(workerId);
  if (!follower) return;
  for (const id of Array.from(follower.runners)) {
    const runner = leader.runners.get(id);
    if (runner) disconnectRunner(leader, runner);
  }
  follower.channel.close();
  leader.followers.delete(workerId);
}

export async function closeLeader(leader: LeaderState): Promise<void> {
  leader.eventStop?.();
  leader.runtime.closed = true;
  leader.runtime.recovery?.dispose();
  await leader.runtime.remote.close(!leader.runtime.abandoned);
  for (const watch of leader.watches.values()) watch.stop();
  leader.watches.clear();
  for (const follower of leader.followers.values()) follower.channel.close();
  leader.followers.clear();
  for (const stop of leader.runtime.stops.values()) stop();
  leader.runtime.stops.clear();
  try {
    if (!leader.runtime.abandoned) await leader.runtime.store.close();
  } finally {
    leader.runtime.pthreads?.terminateAll();
    leader.runtime.opfs.closeAll();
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

async function runMutation(
  leader: LeaderState,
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
    let running = leader.mutations.get(mutationId);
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
            walk(leader.runtime.runner, "mutation", [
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
          if (leader.mutations.get(mutationId) === entry) leader.mutations.delete(mutationId);
        });
      running = entry;
      leader.mutations.set(mutationId, running);
    }
    return await running.promise;
  } finally {
    runner.activeMutations -= 1;
    flushRunnerWatchUpdates(leader, runner);
  }
}

function openWatch(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: "watch.open" }>,
): void {
  stopRunnerWatch(leader, runner, request.watchId);
  const key = watchKey(request.name, { ...request.args, __auth: request.auth ?? null });
  let watch = leader.watches.get(key);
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
    watch.stop = startSharedWatch(leader, watch);
    leader.watches.set(key, watch);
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
  if (hasRemoteSubscriber(watch.subscribers) !== hadRemoteSubscriber) writeRemoteScope(leader);
  runner.watches.set(request.watchId, key);
  runner.post({ id: request.id, op: "result" });
  if (watch.hasValue) {
    queueWatchValue(subscriber, watch.value);
  } else if (watch.error) {
    runner.post({ error: watch.error, op: "watch.error", watchId: request.watchId });
  }
}

function stopRunnerWatch(leader: LeaderState, runner: RunnerState, watchId: number): void {
  const key = runner.watches.get(watchId);
  if (!key) return;
  runner.watches.delete(watchId);
  const subscriberKey = `${runner.id}:${watchId}`;
  const watch = leader.watches.get(key);
  if (!watch) return;
  const hadRemoteSubscriber = hasRemoteSubscriber(watch.subscribers);
  const subscriber = watch.subscribers.get(subscriberKey);
  clearPendingWatchUpdate(subscriber);
  watch.subscribers.delete(subscriberKey);
  if (hasRemoteSubscriber(watch.subscribers) !== hadRemoteSubscriber) writeRemoteScope(leader);
  if (watch.subscribers.size) return;
  watch.retiring = hadRemoteSubscriber;
  watch.stop();
  leader.watches.delete(key);
}

function startSharedWatch(leader: LeaderState, watch: SharedWatch): StopOnUpdate {
  return leader.runtime.runner.watch(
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

function flushRunnerWatchUpdates(leader: LeaderState, runner: RunnerState): void {
  if (runner.activeMutations > 0) return;
  for (const [watchId, key] of runner.watches) {
    const subscriber = leader.watches.get(key)?.subscribers.get(`${runner.id}:${watchId}`);
    if (!subscriber?.pendingUpdate || subscriber.pendingTimer !== undefined) continue;
    queueWatchValue(subscriber, subscriber.pendingValue);
  }
}

function postSpan(leader: LeaderState, span: Span): void {
  for (const runner of leader.runners.values()) {
    if (runner.observed) runner.post({ op: "span", span });
  }
}

// Replication frames reach only clients that configured replication.
function postFrame(leader: LeaderState, frame: ConnectionFrame): void {
  for (const runner of leader.runners.values()) {
    if (runner.remoteConfigured || frame.replication === undefined) {
      runner.post({ frame, op: "connection" });
    }
  }
}

function postRemoteSnapshot(leader: LeaderState, runner: RunnerState): void {
  const frame = leader.runtime.remote.frame;
  if (!runner.remoteConfigured || frame === undefined) return;
  runner.post({ frame, op: "connection" });
}

function hasRemoteSubscriber(subscribers: ReadonlyMap<string, WatchSubscriber>): boolean {
  for (const subscriber of subscribers.values()) {
    if (subscriber.remoteConfigured) return true;
  }
  return false;
}

function writeRemoteScope(leader: LeaderState): void {
  void leader.runtime.runner.remote?.scope.write();
}

function updateClientRemoteConfigured(
  leader: LeaderState,
  runner: RunnerState,
  remoteConfigured: boolean,
): void {
  if (runner.remoteConfigured === remoteConfigured) return;
  runner.remoteConfigured = remoteConfigured;
  let changed = false;
  for (const [watchId, key] of runner.watches) {
    const subscriber = leader.watches.get(key)?.subscribers.get(`${runner.id}:${watchId}`);
    if (subscriber === undefined || subscriber.remoteConfigured === remoteConfigured) continue;
    subscriber.remoteConfigured = remoteConfigured;
    changed = true;
  }
  if (changed) writeRemoteScope(leader);
  stopRemoteIfIdle(leader);
}

function disconnectRunner(leader: LeaderState, runner: RunnerState): void {
  for (const watchId of Array.from(runner.watches.keys())) stopRunnerWatch(leader, runner, watchId);
  leader.runners.delete(runner.id);
  const follower = leader.followers.get(runner.workerId);
  follower?.runners.delete(runner.id);
  stopRemoteIfIdle(leader);
}

function hasRemoteClient(leader: LeaderState): boolean {
  for (const runner of leader.runners.values()) {
    if (runner.remoteConfigured) return true;
  }
  return false;
}

function stopRemoteIfIdle(leader: LeaderState): void {
  if (hasRemoteClient(leader)) return;
  if (leader.remoteIdleStop !== undefined) return;
  if (!leader.runtime.remote.active) return;
  const stopping = leader.runtime.remote.close().catch(() => undefined);
  leader.remoteIdleStop = stopping;
  void stopping.finally(() => {
    if (leader.remoteIdleStop === stopping) leader.remoteIdleStop = undefined;
  });
}
