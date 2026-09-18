import { convexToJson, type Value } from "convex/values";
import type { DiagnosticEvent } from "../../runtime/events";
import { getTimerTime } from "../../lib/time";
import { StoreRecovery, type RecoveryHost } from "../recovery";
import { assertSameRuntimeIdentity, RuntimeIdentityMismatchError } from "../identity";
import {
  copyNativeVisibilityGroup,
  serializeError,
  WorkerCommand,
  WorkerEvent,
  type SerializedError,
  type WatchPatch,
  type WorkerRequest,
  type WorkerResponse,
} from "../protocol";
import { normalizeObject } from "../../runtime/codec";
import type { RunMutationTiming, StopOnUpdate, WatchUpdateInfo } from "../../runtime/runner";
import type { RemoteMutationSettlement } from "../../storage/types";
import { remoteConfigKey } from "../remote";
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
  post: (response: WorkerResponse) => void;
  remoteConfigured: boolean;
  watches: Map<number, string>;
  workerId: string;
}

interface RunningMutation {
  promise: Promise<unknown>;
  reject(error: unknown): void;
  timing?: RunMutationTiming;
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
  identity: import("../protocol").RuntimeIdentity;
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
      localConfigured: this.state.runtime.runner.localConfigured,
      op: PeerOp.Attached,
      coordinationId: BrowserCoordinationContractId,
    } satisfies PeerMessage);
    const runner = this.state.runners.get(localRunnerKey(message.workerId, message.runnerId));
    if (runner) postRemoteSnapshot(this.state, runner);
  }

  followerDelete(workerId: string): void {
    followerDelete(this.state, workerId);
  }

  handle(runner: LeaderRunner, request: WorkerRequest): Promise<void> {
    return handleLeaderRequest(this.state, runner, request);
  }

  enableRecovery(hooks: LeaderRecoveryHooks): StoreRecovery {
    const host: RecoveryHost = {
      emitDegraded: (error) => postEvent(this.state, degradedEvent(error)),
      emitRemoteError: (error) => this.state.runtime.emitRemoteError(error),
      closeRemoteSocket: () => hooks.closeRemoteSocket(),
      deadInstance: (error) => {
        this.state.runtime.abandoned = true;
        this.state.deadError = error;
        postEvent(this.state, degradedEvent(error.message));
        for (const mutation of this.state.mutations.values()) mutation.reject(error);
        this.state.mutations.clear();
        hooks.onDeadInstance(error);
      },
      walWrite: () => this.state.runtime.store.wal.write(),
    };
    const recovery = new StoreRecovery(host);
    this.state.runtime.recovery = recovery;
    this.state.eventStop?.();
    this.state.eventStop = this.state.runtime.runner.subscribeEvents?.((event) => {
      if (event.type === "data" && event.source === "local") {
        recovery.onStoreChange(this.state.runtime.store.wal.checkpointDue());
      }
      postEvent(this.state, event);
    });
    return recovery;
  }

  handlePeerRequest(message: Extract<PeerMessage, { op: typeof PeerOp.Request }>): Promise<void> {
    return handlePeerRequest(this.state, message);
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
  auth: unknown;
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
  pendingUpdate?: Extract<
    WorkerResponse,
    { op: typeof WorkerEvent.WatchPatched } | { op: typeof WorkerEvent.WatchUpdated }
  >;
  pendingValue?: unknown;
  post(message: WorkerResponse): void;
  remoteConfigured: boolean;
  watchId: number;
}

type LeaderRequestHandler<T extends WorkerRequest = WorkerRequest> = (
  leader: LeaderState,
  runner: RunnerState,
  request: T,
) => Promise<void> | void;

type LeaderRequestHandlers = {
  [Code in WorkerRequest["op"]]: LeaderRequestHandler<Extract<WorkerRequest, { op: Code }>>;
};

const leaderRequestHandlers = {
  [WorkerCommand.Close]: handleClose,
  [WorkerCommand.AuthTokenResult]: handleAuthTokenResult,
  [WorkerCommand.Init]: handleUnexpectedInit,
  [WorkerCommand.Upload]: handleUpload,
  [WorkerCommand.Devtools]: handleDevtools,
  [WorkerCommand.DocRead]: handleDocRead,
  [WorkerCommand.CrdtFieldManifestRead]: handleCrdtFieldManifestRead,
  [WorkerCommand.CrdtFieldHasPending]: handleCrdtFieldHasPending,
  [WorkerCommand.CrdtFieldMaterializedRead]: handleCrdtFieldMaterializedRead,
  [WorkerCommand.CrdtFieldRefusalCount]: handleCrdtFieldRefusalCount,
  [WorkerCommand.CrdtFieldRefusalGet]: handleCrdtFieldRefusalGet,
  [WorkerCommand.CrdtFieldRefusalList]: handleCrdtFieldRefusalList,
  [WorkerCommand.CrdtFieldChangeList]: handleCrdtFieldChangeList,
  [WorkerCommand.CrdtFieldRefusalRemove]: handleCrdtFieldRefusalRemove,
  [WorkerCommand.CrdtFieldAuthorExecute]: handleCrdtFieldAuthorExecute,
  [WorkerCommand.CrdtFieldVisibilityEncode]: handleCrdtFieldVisibilityEncode,
  [WorkerCommand.Mutation]: handleMutation,
  [WorkerCommand.Action]: handleAction,
  [WorkerCommand.Query]: handleQuery,
  [WorkerCommand.Route]: handleRoute,
  [WorkerCommand.IdentityRead]: handleIdentityRead,
  [WorkerCommand.IdentityWrite]: handleIdentityWrite,
  [WorkerCommand.RemoteIdentityRead]: handleRemoteIdentityRead,
  [WorkerCommand.RemoteNetworkWrite]: handleRemoteNetworkWrite,
  [WorkerCommand.StorageOwnerWrite]: handleUnexpectedStorageOwnerWrite,
  [WorkerCommand.WatchStart]: handleWatchStart,
  [WorkerCommand.WatchStop]: handleWatchStop,
} satisfies LeaderRequestHandlers;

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
  state.eventStop = options.runtime.runner.subscribeEvents?.((event) => postEvent(state, event));
  options.runtime.emit = (event) => {
    postEvent(state, event);
  };
  options.runtime.emitRemote = (event, settlements) => {
    postEvent(state, event, settlements);
  };
  return state;
}

export async function handleLeaderRequest(
  leader: LeaderState,
  runner: RunnerState,
  request: WorkerRequest,
): Promise<void> {
  try {
    await leaderRequestHandlers[request.op](leader, runner, request as never);
  } catch (error) {
    runner.post({ error: serializeError(error), id: request.id, op: WorkerEvent.Result });
  }
}

function abandonedInstanceError(leader: LeaderState): Error {
  return (
    leader.deadError ??
    new Error("embedded store instance failed repeatedly and cannot be recovered")
  );
}

function degradedEvent(error: string): DiagnosticEvent {
  return { at: getTimerTime(), degradation: "failed", error, type: "runtime" };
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
        postEvent(leader, {
          at: getTimerTime(),
          degradation: "deployment-mismatch",
          error: error.message,
          type: "runtime",
        });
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
    if (message.remote !== undefined) {
      const key = remoteConfigKey(message.remote);
      if (leader.runtime.remoteKey !== undefined && leader.runtime.remoteKey !== key) {
        throw new AttachRejection(
          RejectCode.RemoteMismatch,
          "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
        );
      }
      leader.runtime.remoteKey ??= key;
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
      updateClientRemoteConfigured(leader, existing, message.remote !== undefined);
    } else {
      leader.runners.set(key, {
        activeMutations: 0,
        id: key,
        post,
        remoteConfigured: message.remote !== undefined,
        watches: new Map(),
        workerId: message.workerId,
      });
    }
    if (!follower.monitorStarted) {
      follower.monitorStarted = true;
      monitor(follower);
    }
    if (message.remote !== undefined) {
      void (leader.remoteIdleStop ?? Promise.resolve())
        .then(() => import("../runtime"))
        .then(({ ensureWorkerRemoteStarted }) =>
          ensureWorkerRemoteStarted(leader.runtime, message.remote!, false, post),
        )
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

export async function handlePeerRequest(
  leader: LeaderState,
  message: Extract<PeerMessage, { op: typeof PeerOp.Request }>,
): Promise<void> {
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
        op: WorkerEvent.Result,
      },
    } satisfies PeerMessage);
    return;
  }
  leader.followers
    .get(message.fromWorkerId)
    ?.channel.postMessage(requestAck(leader.leaderEpoch, leader.leaderFence, message.request.id));
  await handleLeaderRequest(leader, runner, message.request);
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
  const { stopWorkerRemote } = await import("../runtime");
  await stopWorkerRemote(leader.runtime, !leader.runtime.abandoned);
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
    args: convexToJson(normalizeObject(args) as Value),
    context: "auth:null",
    name,
  });
}

function handleUnexpectedInit(
  _leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>,
): void {
  runner.post({
    error: serializeError(new Error("Convex embedded worker is already initialized.")),
    id: request.id,
    op: WorkerEvent.Result,
  });
}

function assertActive(leader: LeaderState): void {
  if (leader.runtime.abandoned) throw abandonedInstanceError(leader);
}

async function handleQuery(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Query }>,
): Promise<void> {
  assertActive(leader);
  const result = await leader.runtime.runner.runQuery(request.name, request.args, {
    auth: request.auth as never,
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleDocRead(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.DocRead }>,
): Promise<void> {
  assertActive(leader);
  const document = leader.runtime.runner.doc;
  if (document === undefined) {
    throw new Error("This embedded runtime does not support structural documents.");
  }
  const result = await document.read(request.table, request.rowId, request.field);
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldManifestRead(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldManifestRead }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (field === undefined) throw new Error("WASM storage does not support materialized fields");
  const result = await field.crdtManifestRead({
    table: request.table,
    rowId: request.rowId,
    field: request.field,
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldHasPending(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldHasPending }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (!field?.crdtFieldHasPending)
    throw new Error("WASM storage does not support durable field status");
  const result = await field.crdtFieldHasPending({
    table: request.table,
    rowId: request.rowId,
    field: request.field,
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldMaterializedRead(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldMaterializedRead }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (field === undefined) throw new Error("WASM storage does not support materialized fields");
  const result = await field.crdtMaterializedRead(
    request.table,
    request.rowId,
    request.field,
    request.requestJson,
  );
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldRefusalCount(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldRefusalCount }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (!field?.crdtRefusalCount) throw new Error("WASM storage does not support refusal recovery");
  const result = await field.crdtRefusalCount({
    table: request.table,
    rowId: request.rowId,
    field: request.field,
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldRefusalGet(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldRefusalGet }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (!field?.crdtRefusalGet) throw new Error("WASM storage does not support refusal recovery");
  const result = await field.crdtRefusalGet({
    table: request.table,
    rowId: request.rowId,
    field: request.field,
    id: {
      bytes: Uint8Array.from(request.targetGroupId.bytes),
      key: request.targetGroupId.key,
    },
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldRefusalList(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldRefusalList }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (!field?.crdtRefusalList) throw new Error("WASM storage does not support refusal recovery");
  const result = await field.crdtRefusalList({
    table: request.table,
    rowId: request.rowId,
    field: request.field,
    limit: request.limit,
    ...(request.cursor === undefined ? {} : { cursor: request.cursor }),
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldChangeList(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldChangeList }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (!field?.crdtChangeList) throw new Error("WASM storage does not support change journals");
  const result = await field.crdtChangeList({
    table: request.table,
    rowId: request.rowId,
    field: request.field,
    limit: request.limit,
    ...(request.cursor === undefined ? {} : { cursor: request.cursor }),
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleCrdtFieldRefusalRemove(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldRefusalRemove }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (!field?.crdtRefusalRemove) throw new Error("WASM storage does not support refusal recovery");
  const removed = await field.crdtRefusalRemove({
    table: request.table,
    rowId: request.rowId,
    field: request.field,
    id: {
      bytes: Uint8Array.from(request.targetGroupId.bytes),
      key: request.targetGroupId.key,
    },
  });
  runner.post({ id: request.id, result: removed, op: WorkerEvent.Result });
}

async function handleCrdtFieldVisibilityEncode(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldVisibilityEncode }>,
): Promise<void> {
  assertActive(leader);
  const field = leader.runtime.store.nativeField;
  if (field === undefined) throw new Error("WASM storage does not support materialized fields");
  const encoded = await field.crdtFieldVisibilityEncode(
    {
      table: request.table,
      rowId: request.rowId,
      field: request.field,
      kind: request.kind,
    },
    {
      bytes: Uint8Array.from(request.targetGroupId.bytes),
      key: request.targetGroupId.key,
    },
    request.visible,
  );
  runner.post({
    id: request.id,
    result: copyNativeVisibilityGroup(encoded),
    op: WorkerEvent.Result,
  });
}

async function handleCrdtFieldAuthorExecute(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.CrdtFieldAuthorExecute }>,
): Promise<void> {
  assertActive(leader);
  const startedAt = getTimerTime();
  const executed = leader.runtime.store.crdtFieldAuthorExecute(
    {
      table: request.table,
      rowId: request.rowId,
      field: request.field,
      kind: request.kind,
    },
    request.plan,
  );
  const endedAt = getTimerTime();
  const spanId = `leader:${request.id}`;
  postEvent(leader, {
    at: startedAt,
    id: spanId,
    name: "storage.author",
    phase: "start",
    type: "span",
  });
  postEvent(leader, {
    at: endedAt,
    durationMs: Math.max(0, Math.trunc(endedAt - startedAt)),
    id: spanId,
    name: "storage.author",
    phase: "finish",
    type: "span",
  });
  runner.post({
    id: request.id,
    result: {
      groupId: {
        bytes: Uint8Array.from(executed.groupId.bytes),
        key: executed.groupId.key,
      },
      result: structuredClone(executed.result),
      update: Uint8Array.from(executed.update),
    },
    op: WorkerEvent.Result,
  });
}

async function handleAction(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Action }>,
): Promise<void> {
  assertActive(leader);
  const result = await leader.runtime.runner.runAction(request.name, request.args, {
    allowInternal: true,
    auth: request.auth as never,
  });
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleRoute(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Route }>,
): Promise<void> {
  assertActive(leader);
  const result = await leader.runtime.runner.route(request.name, request.args, request.kind);
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleIdentityRead(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.IdentityRead }>,
): Promise<void> {
  assertActive(leader);
  const result = await leader.runtime.runner.identity.read();
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleIdentityWrite(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.IdentityWrite }>,
): Promise<void> {
  assertActive(leader);
  await leader.runtime.runner.identity.write(request.identityKey);
  runner.post({ id: request.id, result: null, op: WorkerEvent.Result });
}

async function handleRemoteIdentityRead(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.RemoteIdentityRead }>,
): Promise<void> {
  try {
    const result = await leader.runtime.runner.remote?.identity.read();
    runner.post({ id: request.id, result, op: WorkerEvent.Result });
  } catch (error) {
    await leader.runtime.remoteReset?.();
    throw error;
  }
}

async function handleUpload(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Upload }>,
): Promise<void> {
  assertActive(leader);
  const buffer = request.bytes.buffer.slice(
    request.bytes.byteOffset,
    request.bytes.byteOffset + request.bytes.byteLength,
  ) as ArrayBuffer;
  const blob = new Blob([buffer], { type: request.contentType });
  const result = await leader.runtime.runner.handleUpload(request.url, blob);
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleDevtools(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Devtools }>,
): Promise<void> {
  assertActive(leader);
  const result = await leader.runtime.runner.devtools(request.request);
  runner.post({ id: request.id, result, op: WorkerEvent.Result });
}

async function handleMutation(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Mutation }>,
): Promise<void> {
  assertActive(leader);
  runner.activeMutations += 1;
  const mutationId = request.mutationId;
  try {
    let running = leader.mutations.get(mutationId);
    if (running) {
      runner.post({ id: request.id, mutationId, op: WorkerEvent.MutationAccepted });
    } else {
      let rejectRunning!: (error: unknown) => void;
      const entry: RunningMutation = {
        promise: new Promise<unknown>((resolve, reject) => {
          rejectRunning = reject;
          void leader.runtime.runner
            .runMutation(request.name, request.args, {
              auth: request.auth as never,
              mutationIsFresh: request.mutationIsFresh,
              mutationId,
              pushCall: {
                fn: request.name,
                rngSeed: request.rngSeed,
              },
              onAccepted: (acceptedMutationId) =>
                runner.post({
                  id: request.id,
                  mutationId: acceptedMutationId,
                  op: WorkerEvent.MutationAccepted,
                }),
              onTiming: (timing) => {
                entry.timing = timing;
              },
            })
            .then(resolve, reject);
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
    const result = await running.promise;
    runner.post({ id: request.id, result, timing: running.timing, op: WorkerEvent.Result });
  } finally {
    runner.activeMutations -= 1;
    flushRunnerWatchUpdates(leader, runner);
  }
}

function handleWatchStart(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.WatchStart }>,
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
  watch.subscribers.set(subscriberKey, {
    runner,
    hasDeliveredValue: false,
    post: (response) => runner.post(response),
    remoteConfigured: runner.remoteConfigured,
    watchId: request.watchId,
  });
  if (hasRemoteSubscriber(watch.subscribers) !== hadRemoteSubscriber) writeRemoteScope(leader);
  runner.watches.set(request.watchId, key);
  runner.post({ id: request.id, op: WorkerEvent.Result });
  if (watch.hasValue) {
    queueWatchValue(watch.subscribers.get(subscriberKey)!, watch.value);
  } else if (watch.error) {
    runner.post({ error: watch.error, op: WorkerEvent.WatchFailed, watchId: request.watchId });
  }
}

function handleWatchStop(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.WatchStop }>,
): void {
  stopRunnerWatch(leader, runner, request.watchId);
  runner.post({ id: request.id, op: WorkerEvent.Result });
}

function handleClose(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Close }>,
): void {
  disconnectRunner(leader, runner);
  runner.post({ id: request.id, op: WorkerEvent.Result });
}

async function handleAuthTokenResult(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.AuthTokenResult }>,
): Promise<void> {
  const { handleWorkerRemoteAuthResult } = await import("../runtime");
  handleWorkerRemoteAuthResult(leader.runtime, request);
  runner.post({ id: request.id, op: WorkerEvent.Result });
}

async function handleRemoteNetworkWrite(
  leader: LeaderState,
  runner: RunnerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.RemoteNetworkWrite }>,
): Promise<void> {
  const { writeWorkerRemoteNetwork } = await import("../runtime");
  writeWorkerRemoteNetwork(leader.runtime, request.online);
  runner.post({ id: request.id, op: WorkerEvent.Result });
}

function handleUnexpectedStorageOwnerWrite(
  _leader: LeaderState,
  _runner: RunnerState,
  _request: Extract<WorkerRequest, { op: typeof WorkerCommand.StorageOwnerWrite }>,
): never {
  throw new Error("Storage ownership grants are local to the requesting page runtime.");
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
  return leader.runtime.runner.onUpdate(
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
          op: WorkerEvent.WatchFailed,
          watchId: subscriber.watchId,
        });
      }
    },
    {
      auth: watch.auth as never,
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
          op: WorkerEvent.WatchUpdated,
          value,
          watchId: subscriber.watchId,
        }
      : {
          op: WorkerEvent.WatchPatched,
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
  if (typeof value !== "object" || value === null) return undefined;
  const id = (value as { _id?: unknown })._id;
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

function postEvent(
  leader: LeaderState,
  event: DiagnosticEvent,
  settlements?: readonly RemoteMutationSettlement[],
): void {
  const forwarded =
    event.type === "remote"
      ? {
          ...event,
          incarnation: leader.leaderEpoch,
          leaderFence: leader.leaderFence,
        }
      : event;
  const response: WorkerResponse = {
    event: forwarded,
    op: WorkerEvent.Event,
    ...(settlements?.length === 0 || settlements === undefined
      ? {}
      : { settlements: [...settlements] }),
  };
  for (const runner of leader.runners.values()) {
    if (canReadEvent(runner, forwarded)) runner.post(response);
  }
}

function postRemoteSnapshot(leader: LeaderState, runner: RunnerState): void {
  if (!runner.remoteConfigured || !leader.runtime.remoteEvent) return;
  runner.post({
    event: {
      ...leader.runtime.remoteEvent,
      incarnation: leader.leaderEpoch,
      leaderFence: leader.leaderFence,
    },
    op: WorkerEvent.Event,
  });
}

function canReadEvent(runner: RunnerState, event: DiagnosticEvent): boolean {
  return runner.remoteConfigured || !isRemoteScopedEvent(event);
}

function isRemoteScopedEvent(event: DiagnosticEvent): boolean {
  return (
    event.type === "remote" ||
    event.type === "conflict" ||
    (event.type === "data" && event.source === "remote")
  );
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
  if (
    leader.runtime.remoteKey === undefined &&
    leader.runtime.remoteReady === undefined &&
    leader.runtime.remoteStartTimer === undefined &&
    leader.runtime.remoteStop === undefined
  ) {
    return;
  }
  const stopping = import("../runtime")
    .then(({ stopWorkerRemote }) => {
      if (hasRemoteClient(leader)) return;
      return stopWorkerRemote(leader.runtime);
    })
    .catch(() => undefined);
  leader.remoteIdleStop = stopping;
  void stopping.finally(() => {
    if (leader.remoteIdleStop === stopping) leader.remoteIdleStop = undefined;
  });
}
