import type { UserIdentity } from "convex/server";
import type {
  Runner,
  RunnerDevtoolsRequest,
  RunnerRoute,
  RunMutationOptions,
  RunOptions,
  StopOnUpdate,
} from "../runtime/runner";
import { functionName } from "../runtime/service";
import { failed, type ConnectionFrame, type ConnectionListener } from "../runtime/connection";
import type { ConvexEmbeddedRemoteOptions } from "../runtime/client";
import type { FunctionReference } from "../runtime/functions";
import { getTimerTime } from "../lib/time";
import { callSafely } from "../runtime/call";
import { randomId } from "../lib/random";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import type {
  NativeFieldChangePage,
  NativeFieldPageRequest,
  NativeFieldSurface,
  NativeFieldRefusal,
  NativeFieldRefusalPage,
  RemoteIdentity,
} from "../storage/types";
import { openNativeFieldBackend, type FieldSettlementListener } from "../runtime/field";
import type { Span } from "../runtime/trace";
import { relay, subscribe } from "./listener";
import {
  copyNativeVisibilityGroup,
  deserializeError,
  serializeError,
  type EmbeddedWorker,
  type EmbeddedWorkerSource,
  type RuntimeIdentity,
  type WatchPatch,
  WorkerCommand,
  type WorkerCommandCode,
  WorkerEvent,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";
import { workerResponse } from "./coordinator/protocol";
import { record } from "../lib/record";

type FieldPageOperation =
  | typeof WorkerCommand.MergeFieldRefusalList
  | typeof WorkerCommand.MergeFieldChangeList;

export interface WorkerRunnerInit {
  acceptedResultTimeoutMs?: number;
  closeTimeoutMs?: number;
  debug?: boolean;
  identity?: RuntimeIdentity;
  initTimeoutMs?: number;
  onDispose?: (error: Error) => void;
  remote?: ConvexEmbeddedRemoteOptions;
  remoteAuth?: (args: { forceRefreshToken: boolean }) => Promise<string | null> | string | null;
  requestTimeoutMs?: number;
  storagePath: string;
  storageOwner?: boolean | Promise<boolean>;
  setup?: { graphHash: string; reference: string };
}

interface PendingRequest {
  accepted: boolean;
  onAccepted: ((this: void, mutationId: string) => void) | undefined;
  requestStartedAt: number;
  reject(error: unknown): void;
  resolve(value: unknown): void;
  timer: ReturnType<typeof setTimeout> | undefined;
  timeoutMs: number | undefined;
  timeoutPolicy: "fatal" | "reject" | undefined;
  op: WorkerCommandCode;
}

interface WatchCallbacks {
  callback(value: unknown): void;
  lastValue: unknown;
  onError(error: unknown): void;
  started: boolean;
  stopped: boolean;
}

const DEFAULT_REQUEST_TIMEOUT_MS = 30_000;
const DEFAULT_INIT_TIMEOUT_MS = 15_000;
const DEFAULT_ACCEPTED_RESULT_TIMEOUT_MS = 300_000;
const DEFAULT_CLOSE_TIMEOUT_MS = 1_000;

type Response<Op extends WorkerResponse["op"]> = Extract<WorkerResponse, { op: Op }>;

type WorkerEventHandlers = {
  [Op in WorkerResponse["op"]]: (runner: WorkerRunner, message: Response<Op>) => void;
};

const workerEventHandlers: WorkerEventHandlers = {
  [WorkerEvent.Result]: (runner, message) => runner.handleResult(message),
  [WorkerEvent.MutationAccepted]: (runner, message) => runner.handleMutationAccepted(message),
  [WorkerEvent.WatchUpdated]: (runner, message) => runner.handleWatchUpdated(message),
  [WorkerEvent.WatchPatched]: (runner, message) => runner.handleWatchPatched(message),
  [WorkerEvent.WatchFailed]: (runner, message) => runner.handleWatchFailed(message),
  [WorkerEvent.Debug]: (runner, message) => runner.handleDebug(message),
  [WorkerEvent.Span]: (runner, message) => runner.handleSpan(message),
  [WorkerEvent.Connection]: (runner, message) => runner.handleConnection(message),
  [WorkerEvent.Settled]: (runner, message) => runner.handleSettled(message),
  [WorkerEvent.AuthTokenRequest]: (runner, message) => runner.handleAuthTokenRequest(message),
  [WorkerEvent.Terminal]: (runner, message) => runner.handleTerminal(message),
};

function handleWorkerEvent<Op extends WorkerResponse["op"]>(
  runner: WorkerRunner,
  message: Response<Op>,
): void {
  const handle: WorkerEventHandlers[Op] = workerEventHandlers[message.op];
  handle(runner, message);
}

export class IndeterminateMutationError extends Error {
  constructor(message = "Mutation was accepted but its final result is indeterminate.") {
    super(message);
    this.name = "ConvexEmbeddedMutationIndeterminateError";
  }
}

export class WorkerRunner implements Runner {
  readonly local = { configured: false };
  private readonly runnerId = randomId("runner");
  private closed = false;
  private closedError = new Error("ConvexEmbeddedClient has already been closed.");
  private nextId = 1;
  private nextWatchId = 1;
  private readonly acceptedResultTimeoutMs: number;
  private readonly closeTimeoutMs: number;
  private readonly pending = new Map<number, PendingRequest>();
  private readonly ready: Promise<unknown>;
  private readonly initTimeoutMs: number;
  private readonly onDispose: ((error: Error) => void) | undefined;
  private readonly requestTimeoutMs: number;
  private readonly connectionListeners = new Set<ConnectionListener>();
  private readonly fieldSettlementListeners = new Set<FieldSettlementListener>();
  private readonly remoteAuth:
    | ((args: { forceRefreshToken: boolean }) => Promise<string | null> | string | null)
    | undefined;
  private readonly watches = new Map<number, WatchCallbacks>();
  private readonly worker: EmbeddedWorker;
  constructor(source: EmbeddedWorkerSource, init?: WorkerRunnerInit) {
    this.worker = typeof source === "function" ? source() : source;
    debugHook()?.({
      detail: { runnerId: this.runnerId },
      phase: "main:worker:init",
      source: "worker",
    });
    this.acceptedResultTimeoutMs =
      init?.acceptedResultTimeoutMs ?? DEFAULT_ACCEPTED_RESULT_TIMEOUT_MS;
    this.closeTimeoutMs = init?.closeTimeoutMs ?? DEFAULT_CLOSE_TIMEOUT_MS;
    this.onDispose = init?.onDispose;
    this.requestTimeoutMs = init?.requestTimeoutMs ?? DEFAULT_REQUEST_TIMEOUT_MS;
    this.initTimeoutMs = init?.initTimeoutMs ?? init?.requestTimeoutMs ?? DEFAULT_INIT_TIMEOUT_MS;
    this.remoteAuth = init?.remoteAuth;
    this.worker.addEventListener("message", this.onMessage);
    this.worker.addEventListener("error", this.onWorkerError);
    this.worker.addEventListener("messageerror", this.onWorkerError);
    this.worker.start?.();
    this.ready = init
      ? Promise.resolve(init.storageOwner ?? false).then(async (storageOwner) => {
          const localConfigured = await this.request<boolean | undefined>(
            {
              runnerId: this.runnerId,
              debug: init.debug ?? debugHook() !== undefined,
              id: this.allocateId(),
              identity: init.identity,
              setup: init.setup,
              remote: init.remote
                ? {
                    authFetchToken: init.remoteAuth !== undefined,
                    convexClientHeader: init.remote.convexClientHeader,
                    moduleGraphHash: init.identity?.moduleGraphHash ?? "local",
                    operationTimeoutMs: init.remote.operationTimeoutMs,
                    contractId: init.identity?.contractId ?? CURRENT_WIRE_CONTRACT_ID,
                    receiveTimeoutMs: init.remote.receiveTimeoutMs,
                    schemaHash: init.identity?.schemaHash ?? "local",
                    url: init.remote.url,
                  }
                : undefined,
              storagePath: init.storagePath,
              storageOwner,
              op: WorkerCommand.Init,
            },
            { timeoutMs: this.initTimeoutMs },
          );
          this.local.configured = localConfigured === true;
        })
      : Promise.resolve();
    this.ready.catch(() => undefined);
  }

  initialized(): Promise<unknown> {
    return this.ready;
  }

  readonly identity = {
    read: async () => {
      await this.ready;
      return await this.request<{ identity: UserIdentity | null; identityKey: string } | undefined>(
        {
          runnerId: this.runnerId,
          id: this.allocateId(),
          op: WorkerCommand.IdentityRead,
        },
        { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
      );
    },
    write: async (identityKey: string) => {
      await this.ready;
      await this.request(
        {
          runnerId: this.runnerId,
          id: this.allocateId(),
          identityKey,
          op: WorkerCommand.IdentityWrite,
        },
        { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
      );
    },
  };

  readonly remote = {
    identity: {
      read: async () => {
        await this.ready;
        return await this.request<RemoteIdentity | undefined>(
          {
            runnerId: this.runnerId,
            id: this.allocateId(),
            op: WorkerCommand.RemoteIdentityRead,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
    },
    network: {
      write: async (online: boolean) => {
        await this.ready;
        await this.request(
          {
            runnerId: this.runnerId,
            id: this.allocateId(),
            online,
            op: WorkerCommand.RemoteNetworkWrite,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
    },
    scope: { write: async () => undefined },
  };

  readonly doc = {
    read: async (table: string, rowId: string, field: string) => {
      await this.ready;
      return await this.request<ArrayBuffer | undefined>(
        {
          runnerId: this.runnerId,
          field,
          id: this.allocateId(),
          op: WorkerCommand.DocRead,
          rowId,
          table,
        },
        { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
      );
    },
  };

  readonly mergeFieldAuthor = {
    execute: async (
      request: {
        table: string;
        rowId: string;
        field: string;
        kind: "count" | "doc" | "set" | "text";
      },
      plan: string,
    ) => {
      await this.ready;
      const executed = await this.request<{
        groupId: { bytes: Uint8Array; key: string };
        result: unknown;
        update: Uint8Array;
      }>(
        {
          runnerId: this.runnerId,
          field: request.field,
          id: this.allocateId(),
          kind: request.kind,
          op: WorkerCommand.MergeFieldAuthorExecute,
          plan: structuredClone(plan),
          rowId: request.rowId,
          table: request.table,
        },
        { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
      );
      return {
        groupId: {
          bytes: Uint8Array.from(executed.groupId.bytes),
          key: executed.groupId.key,
        },
        result: structuredClone(executed.result),
        update: Uint8Array.from(executed.update),
      };
    },
  };

  readonly field: NonNullable<Runner["field"]> = {
    open: (address, apply) =>
      openNativeFieldBackend(
        this.browserFieldSurface(),
        address,
        apply,
        (listener) =>
          this.trace.subscribe((span) => {
            const commit = committed(span);
            if (commit) listener({ ...commit, deletes: [], docWrites: [], type: "data" });
          }),
        (listener) => subscribe(this.fieldSettlementListeners, listener),
      ),
    settled: (rejected: boolean) => this.settleFields(rejected),
  };

  private browserFieldSurface(): NativeFieldSurface {
    return {
      mergeFieldHasPending: async ({ table, rowId, field }) => {
        await this.ready;
        return await this.request<boolean>(
          {
            runnerId: this.runnerId,
            field,
            id: this.allocateId(),
            op: WorkerCommand.MergeFieldHasPending,
            rowId,
            table,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
      mergeManifestRead: async ({ table, rowId, field }) => {
        await this.ready;
        return await this.request<{ epoch: number | bigint } | null | undefined>(
          {
            runnerId: this.runnerId,
            field,
            id: this.allocateId(),
            op: WorkerCommand.MergeFieldManifestRead,
            rowId,
            table,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
      mergeMaterializedRead: async (table, rowId, field, requestJson) => {
        await this.ready;
        return await this.request<string | null | undefined>(
          {
            runnerId: this.runnerId,
            field,
            id: this.allocateId(),
            op: WorkerCommand.MergeFieldMaterializedRead,
            requestJson,
            rowId,
            table,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
      mergeRefusalCount: async ({ table, rowId, field }) => {
        await this.ready;
        return await this.request<number | bigint>(
          {
            runnerId: this.runnerId,
            field,
            id: this.allocateId(),
            op: WorkerCommand.MergeFieldRefusalCount,
            rowId,
            table,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
      mergeRefusalGet: async ({ table, rowId, field, id: targetGroupId }) => {
        await this.ready;
        return await this.request<NativeFieldRefusal | null | undefined>(
          {
            runnerId: this.runnerId,
            field,
            id: this.allocateId(),
            op: WorkerCommand.MergeFieldRefusalGet,
            rowId,
            table,
            targetGroupId: {
              bytes: Uint8Array.from(targetGroupId.bytes),
              key: targetGroupId.key,
            },
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
      mergeRefusalList: async ({ table, rowId, field, limit, cursor }) => {
        return await this.readFieldPage<NativeFieldRefusalPage>(
          WorkerCommand.MergeFieldRefusalList,
          { table, rowId, field, limit, ...(cursor === undefined ? {} : { cursor }) },
        );
      },
      mergeChangeList: async ({ table, rowId, field, limit, cursor }) => {
        return await this.readFieldPage<NativeFieldChangePage>(WorkerCommand.MergeFieldChangeList, {
          table,
          rowId,
          field,
          limit,
          ...(cursor === undefined ? {} : { cursor }),
        });
      },
      mergeRefusalRemove: async ({ table, rowId, field, id: targetGroupId }) => {
        await this.ready;
        return await this.request<boolean>(
          {
            runnerId: this.runnerId,
            field,
            id: this.allocateId(),
            op: WorkerCommand.MergeFieldRefusalRemove,
            rowId,
            table,
            targetGroupId: {
              bytes: Uint8Array.from(targetGroupId.bytes),
              key: targetGroupId.key,
            },
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
      mergeFieldAuthorExecute: async (request, plan) => {
        const executed = await this.mergeFieldAuthor.execute(request, plan);
        return {
          groupId: {
            bytes: Uint8Array.from(executed.groupId.bytes),
            key: executed.groupId.key,
          },
          result: structuredClone(executed.result),
          update: Uint8Array.from(executed.update),
        };
      },
      mergeFieldVisibilityEncode: async (request, targetGroupId, visible) => {
        await this.ready;
        const encoded = await this.request<{
          groupId: { bytes: Uint8Array; key: string };
          operationId: { bytes: Uint8Array; key: string };
          update: Uint8Array;
        }>(
          {
            runnerId: this.runnerId,
            field: request.field,
            id: this.allocateId(),
            kind: request.kind,
            op: WorkerCommand.MergeFieldVisibilityEncode,
            rowId: request.rowId,
            table: request.table,
            targetGroupId: {
              bytes: Uint8Array.from(targetGroupId.bytes),
              key: targetGroupId.key,
            },
            visible,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
        return copyNativeVisibilityGroup(encoded);
      },
    };
  }

  private async readFieldPage<Result>(
    op: FieldPageOperation,
    { table, rowId, field, limit, cursor }: NativeFieldPageRequest,
  ): Promise<Result> {
    await this.ready;
    return await this.request<Result>(
      {
        runnerId: this.runnerId,
        ...(cursor === undefined ? {} : { cursor }),
        field,
        id: this.allocateId(),
        limit,
        op,
        rowId,
        table,
      },
      { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
    );
  }

  readonly storage = {
    owner: {
      write: async () => {
        await this.ready;
        await this.request(
          {
            runnerId: this.runnerId,
            id: this.allocateId(),
            op: WorkerCommand.StorageOwnerWrite,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
    },
  };

  async route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ): Promise<RunnerRoute> {
    await this.ready;
    return this.request<RunnerRoute>(
      {
        args,
        runnerId: this.runnerId,
        id: this.allocateId(),
        kind,
        name: functionName(ref),
        op: WorkerCommand.Route,
      },
      { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
    );
  }

  async query(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunOptions = {},
  ): Promise<unknown> {
    return this.runFunction(WorkerCommand.Query, ref, args, options);
  }

  async mutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    await this.ready;
    const id = this.allocateId();
    const generatedMutationId = options.mutationId === undefined;
    return this.request(
      {
        args,
        auth: options.auth,
        runnerId: this.runnerId,
        id,
        mutationIsFresh: generatedMutationId,
        mutationId: options.mutationId ?? `${this.runnerId}:${id}`,
        name: functionName(ref),
        op: WorkerCommand.Mutation,
        rngSeed: randomId("rng"),
      },
      { onAccepted: options.onAccepted, timeoutMs: this.requestTimeoutMs },
    );
  }

  async action(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunOptions = {},
  ): Promise<unknown> {
    return this.runFunction(WorkerCommand.Action, ref, args, options);
  }

  private async runFunction(
    op: typeof WorkerCommand.Query | typeof WorkerCommand.Action,
    ref: FunctionReference,
    args: Record<string, unknown>,
    options: RunOptions,
  ): Promise<unknown> {
    await this.ready;
    return this.request(
      {
        args,
        auth: options.auth,
        runnerId: this.runnerId,
        id: this.allocateId(),
        name: functionName(ref),
        op,
      },
      { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
    );
  }

  async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    await this.ready;
    const bytes = new Uint8Array(await blob.arrayBuffer());
    return this.request<{ storageId: string }>(
      {
        bytes,
        runnerId: this.runnerId,
        contentType: blob.type || undefined,
        id: this.allocateId(),
        op: WorkerCommand.Upload,
        url,
      },
      {
        timeoutMs: this.requestTimeoutMs,
        timeoutPolicy: "reject",
        transfer: [bytes.buffer],
      },
    );
  }

  async devtools(request: RunnerDevtoolsRequest): Promise<unknown> {
    await this.ready;
    return this.request(
      {
        runnerId: this.runnerId,
        id: this.allocateId(),
        op: WorkerCommand.Devtools,
        request,
      },
      { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
    );
  }

  /** Spans the worker forwards, published here while anyone listens. */
  readonly trace = relay("page", (listening) => this.listen(listening));

  readonly connection = {
    subscribe: (listener: ConnectionListener): StopOnUpdate =>
      subscribe(this.connectionListeners, listener),
  };

  private listen(listening: boolean): void {
    void this.ready
      .then(() =>
        this.request(
          {
            runnerId: this.runnerId,
            id: this.allocateId(),
            listen: listening,
            op: WorkerCommand.TraceListen,
          },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        ),
      )
      .catch(() => undefined);
  }

  private settleFields(rejected: boolean): void {
    for (const listener of Array.from(this.fieldSettlementListeners)) {
      callSafely(() => listener(rejected));
    }
  }

  private publish(frame: ConnectionFrame): void {
    for (const listener of Array.from(this.connectionListeners)) callSafely(() => listener(frame));
  }

  invalidate(): void {}

  rerun(): void {}

  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: (value: unknown) => void,
    onError: (error: unknown) => void = () => undefined,
    options: RunOptions = {},
  ): () => void {
    this.ensureOpen();
    const watchId = this.nextWatchId++;
    const watch: WatchCallbacks = {
      callback,
      lastValue: undefined,
      onError,
      started: false,
      stopped: false,
    };
    this.watches.set(watchId, watch);
    void this.ready
      .then(async () => {
        if (watch.stopped || this.closed) return;
        watch.started = true;
        await this.request(
          {
            args,
            auth: options.auth,
            runnerId: this.runnerId,
            id: this.allocateId(),
            name: functionName(ref),
            op: WorkerCommand.WatchStart,
            watchId,
          },
          {},
        );
        if (watch.stopped && !this.closed) {
          await this.request(
            {
              runnerId: this.runnerId,
              id: this.allocateId(),
              op: WorkerCommand.WatchStop,
              watchId,
            },
            { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
          ).catch(() => undefined);
        }
      })
      .catch((error) => {
        this.watches.delete(watchId);
        onError(error);
      });
    return () => {
      const current = this.watches.get(watchId);
      if (!current) return;
      current.stopped = true;
      this.watches.delete(watchId);
      if (this.closed || !current.started) return;
      void this.ready
        .then(() =>
          this.request(
            {
              runnerId: this.runnerId,
              id: this.allocateId(),
              op: WorkerCommand.WatchStop,
              watchId,
            },
            { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
          ),
        )
        .catch(() => undefined);
    };
  }

  async close(): Promise<void> {
    if (this.closed) return;
    let graceful = false;
    try {
      await this.request(
        {
          runnerId: this.runnerId,
          id: this.allocateId(),
          op: WorkerCommand.Close,
        },
        { allowClosed: true, timeoutMs: this.closeTimeoutMs },
      );
      graceful = true;
    } catch {
    } finally {
      this.dispose(new Error("ConvexEmbeddedClient has already been closed."), {
        terminate: !graceful,
      });
    }
  }

  terminate(): void {
    this.dispose(new Error("ConvexEmbeddedClient worker was terminated during page teardown."));
  }

  private request<T = unknown>(
    message: WorkerRequest,
    options: {
      allowClosed?: boolean;
      onAccepted?(this: void, mutationId: string): void;
      timeoutMs?: number;
      timeoutPolicy?: "fatal" | "reject";
      transfer?: object[];
    } = {},
  ): Promise<T> {
    if (!options.allowClosed) this.ensureOpen();
    return new Promise((resolve, reject) => {
      // The worker's result is whatever the request's caller asked for.
      const resolveUnknown = (value: unknown) => resolve(value as T);
      const requestStartedAt = getTimerTime();
      const pending: PendingRequest = {
        accepted: false,
        onAccepted: options.onAccepted,
        requestStartedAt,
        reject,
        resolve: resolveUnknown,
        timer: undefined,
        timeoutMs: options.timeoutMs,
        timeoutPolicy: options.timeoutPolicy,
        op: message.op,
      };
      this.pending.set(message.id, pending);
      pending.timer = this.requestTimeout(message.id);
      try {
        this.worker.postMessage(message, options.transfer);
      } catch (error) {
        if (pending.timer !== undefined) clearTimeout(pending.timer);
        this.pending.delete(message.id);
        reject(error);
      }
    });
  }

  private requestTimeout(id: number): ReturnType<typeof setTimeout> | undefined {
    const pending = this.pending.get(id);
    if (!pending || pending.timeoutMs === undefined) return undefined;
    return setTimeout(() => {
      const current = this.pending.get(id);
      if (!current) return;
      if (current.op === WorkerCommand.Mutation && current.accepted) {
        this.rejectAcceptedMutation(id);
        return;
      }
      const timeout = new Error(
        `ConvexEmbeddedClient worker request "${commandName(current.op)}" timed out after ${current.timeoutMs}ms${current.op === WorkerCommand.Init ? " without progress" : ""}.`,
      );
      if (current.timeoutPolicy === "reject") {
        this.pending.delete(id);
        current.reject(timeout);
        return;
      }
      this.dispose(new Error(`${timeout.message} Worker was terminated.`));
    }, pending.timeoutMs);
  }

  private writeInitProgress(): void {
    for (const [id, pending] of this.pending) {
      if (pending.op !== WorkerCommand.Init || pending.timeoutMs === undefined) continue;
      if (pending.timer !== undefined) clearTimeout(pending.timer);
      pending.timer = this.requestTimeout(id);
    }
  }

  private allocateId(): number {
    return this.nextId++;
  }

  private ensureOpen(): void {
    if (this.closed) {
      throw this.closedError;
    }
  }

  private dispose(error: Error, options: { terminate?: boolean } = {}): void {
    if (this.closed) return;
    this.closed = true;
    this.closedError = error;
    this.worker.removeEventListener("message", this.onMessage);
    this.worker.removeEventListener("error", this.onWorkerError);
    this.worker.removeEventListener("messageerror", this.onWorkerError);
    if (options.terminate ?? true) {
      this.worker.close?.();
      this.worker.terminate?.();
    }
    try {
      this.onDispose?.(error);
    } catch {}
    for (const pending of this.pending.values()) {
      if (pending.timer !== undefined) clearTimeout(pending.timer);
      pending.reject(
        pending.op === WorkerCommand.Mutation && pending.accepted
          ? new IndeterminateMutationError()
          : error,
      );
    }
    this.pending.clear();
    for (const watch of this.watches.values()) {
      if (!watch.stopped) callWatchError(watch, error);
    }
    this.watches.clear();
  }

  private readonly onMessage = (event: { data: unknown }): void => {
    const message = workerResponse(event.data);
    if (message !== undefined) {
      handleWorkerEvent(this, message);
      return;
    }

    const hook = debugHook();
    if (hook) {
      hook({ detail: event.data, phase: "worker:protocol:unknown-message", source: "worker" });
      console.warn("ConvexEmbeddedClient ignored unknown worker message.", message);
    }
  };

  handleResult(message: Response<typeof WorkerEvent.Result>): void {
    const pending = this.pending.get(message.id);
    if (!pending) return;
    this.pending.delete(message.id);
    if (pending.timer !== undefined) clearTimeout(pending.timer);
    if (message.error) pending.reject(deserializeError(message.error));
    else pending.resolve(message.result);
  }

  handleMutationAccepted(message: Response<typeof WorkerEvent.MutationAccepted>): void {
    const id = message.id;
    const pending = this.pending.get(id);
    if (!pending || pending.op !== WorkerCommand.Mutation) return;
    if (pending.accepted) return;
    if (pending.timer !== undefined) clearTimeout(pending.timer);
    pending.accepted = true;
    pending.onAccepted?.(message.mutationId);
    pending.timer = setTimeout(() => {
      this.rejectAcceptedMutation(id);
    }, this.acceptedResultTimeoutMs);
  }

  handleWatchUpdated(message: Response<typeof WorkerEvent.WatchUpdated>): void {
    const watch = this.watches.get(message.watchId);
    if (!watch || watch.stopped) return;
    watch.lastValue = message.value;
    watch.callback(message.value);
  }

  handleWatchPatched(message: Response<typeof WorkerEvent.WatchPatched>): void {
    const watch = this.watches.get(message.watchId);
    if (!watch || watch.stopped) return;
    try {
      const value = applyWatchPatch(watch.lastValue, message.patch);
      watch.lastValue = value;
      watch.callback(value);
    } catch (error) {
      watch.onError(error);
    }
  }

  handleWatchFailed(message: Response<typeof WorkerEvent.WatchFailed>): void {
    const watch = this.watches.get(message.watchId);
    if (!watch?.stopped) watch?.onError(deserializeError(message.error));
  }

  handleDebug(message: Response<typeof WorkerEvent.Debug>): void {
    debugHook()?.({ detail: message.detail, phase: message.phase, source: "worker" });
  }

  handleSpan(message: Response<typeof WorkerEvent.Span>): void {
    this.trace.publish(message.span);
  }

  // A local `starting` frame is the worker's open progress: the init watchdog re-arms on it.
  handleConnection(message: Response<typeof WorkerEvent.Connection>): void {
    if (message.frame.local?.status === "starting") this.writeInitProgress();
    this.publish(message.frame);
  }

  handleSettled(message: Response<typeof WorkerEvent.Settled>): void {
    this.settleFields(message.rejected);
  }

  handleAuthTokenRequest(message: Response<typeof WorkerEvent.AuthTokenRequest>): void {
    const id = this.allocateId();
    const forceRefreshToken = message.forceRefreshToken === true;
    void Promise.resolve()
      .then(async () => (await this.remoteAuth?.({ forceRefreshToken })) ?? null)
      .then(
        (token) => {
          this.worker.postMessage({
            authRequestId: message.authRequestId,
            runnerId: this.runnerId,
            id,
            op: WorkerCommand.AuthTokenResult,
            token,
          });
        },
        (error) => {
          this.worker.postMessage({
            authRequestId: message.authRequestId,
            runnerId: this.runnerId,
            error: serializeError(error),
            id,
            op: WorkerCommand.AuthTokenResult,
          });
        },
      );
  }

  handleTerminal(message: Response<typeof WorkerEvent.Terminal>): void {
    this.dispose(deserializeError(message.error));
  }

  private readonly onWorkerError = (event: unknown): void => {
    const error = workerEventError(event);
    if (!this.closed) this.publish(failed(error));
    this.dispose(error);
  };

  private rejectAcceptedMutation(id: number): void {
    const pending = this.pending.get(id);
    if (!pending || pending.op !== WorkerCommand.Mutation || !pending.accepted) return;
    this.pending.delete(id);
    if (pending.timer !== undefined) clearTimeout(pending.timer);
    pending.reject(
      new IndeterminateMutationError(
        `Mutation was accepted but did not return a final result within ${this.acceptedResultTimeoutMs}ms.`,
      ),
    );
  }
}

/** A closed `store.commit` span as the table change a field handle refreshes on, or `undefined`. */
function committed(
  span: Span,
): { at: number; changedTables: string[]; source: "local" | "remote" } | undefined {
  if (span.name !== "store.commit" || span.end === undefined) return undefined;
  const { source, tables } = span.attributes;
  if (source !== "local" && source !== "remote") return undefined;
  const changedTables = Array.isArray(tables)
    ? tables.flatMap((table) => (typeof table === "string" ? [table] : []))
    : [];
  return { at: span.end, changedTables, source };
}

function commandName(op: WorkerCommandCode): string {
  return workerCommandNames.get(op) ?? `unknown:${op}`;
}

const workerCommandNames = new Map<WorkerCommandCode, string>([
  [WorkerCommand.Init, "init"],
  [WorkerCommand.Query, "query"],
  [WorkerCommand.Action, "action"],
  [WorkerCommand.DocRead, "docRead"],
  [WorkerCommand.MergeFieldAuthorExecute, "mergeFieldAuthorExecute"],
  [WorkerCommand.MergeFieldHasPending, "mergeFieldHasPending"],
  [WorkerCommand.MergeFieldManifestRead, "mergeFieldManifestRead"],
  [WorkerCommand.MergeFieldMaterializedRead, "mergeFieldMaterializedRead"],
  [WorkerCommand.MergeFieldRefusalCount, "mergeFieldRefusalCount"],
  [WorkerCommand.MergeFieldRefusalGet, "mergeFieldRefusalGet"],
  [WorkerCommand.MergeFieldRefusalList, "mergeFieldRefusalList"],
  [WorkerCommand.MergeFieldChangeList, "mergeFieldChangeList"],
  [WorkerCommand.MergeFieldRefusalRemove, "mergeFieldRefusalRemove"],
  [WorkerCommand.MergeFieldVisibilityEncode, "mergeFieldVisibilityEncode"],
  [WorkerCommand.Mutation, "mutation"],
  [WorkerCommand.Upload, "upload"],
  [WorkerCommand.Devtools, "devtools"],
  [WorkerCommand.WatchStart, "watchStart"],
  [WorkerCommand.WatchStop, "watchStop"],
  [WorkerCommand.Close, "close"],
  [WorkerCommand.AuthTokenResult, "authTokenResult"],
  [WorkerCommand.Route, "route"],
  [WorkerCommand.IdentityRead, "identityRead"],
  [WorkerCommand.IdentityWrite, "identityWrite"],
  [WorkerCommand.RemoteIdentityRead, "remoteIdentityRead"],
  [WorkerCommand.RemoteNetworkWrite, "remoteNetworkWrite"],
  [WorkerCommand.StorageOwnerWrite, "storageOwnerWrite"],
  [WorkerCommand.TraceListen, "traceListen"],
]);

function workerEventError(event: unknown): Error {
  const value = record(event) ?? {};
  if (value.error instanceof Error) return value.error;
  const message = typeof value.message === "string" ? value.message : "";
  const location = workerEventLocation(value);
  if (message.length > 0) {
    return new Error(location ? `${message} (${location})` : message);
  }
  const type = typeof value.type === "string" && value.type.length > 0 ? value.type : "error";
  return new Error(
    `ConvexEmbeddedClient worker failed: ${type}${location ? ` (${location})` : ""}.`,
  );
}

function workerEventLocation(value: Record<string, unknown>): string {
  if (typeof value.filename !== "string" || value.filename.length === 0) return "";
  const line = typeof value.lineno === "number" ? value.lineno : undefined;
  const column = typeof value.colno === "number" ? value.colno : undefined;
  if (line === undefined) return value.filename;
  return column === undefined ? `${value.filename}:${line}` : `${value.filename}:${line}:${column}`;
}

function callWatchError(watch: WatchCallbacks, error: Error): void {
  try {
    watch.onError(error);
  } catch {}
}

function applyWatchPatch(value: unknown, patch: WatchPatch): unknown {
  if (patch.kind !== "arrayRows" || !Array.isArray(value) || value.length !== patch.length) {
    throw new Error("Embedded watch patch cannot be applied to the cached query result.");
  }
  const next = value.slice();
  for (const change of patch.changes) {
    if (!Number.isInteger(change.index) || change.index < 0 || change.index >= next.length) {
      throw new Error("Embedded watch patch contains an invalid row index.");
    }
    next[change.index] = change.value;
  }
  return next;
}

function debugHook():
  | ((event: { detail?: unknown; phase: string; source: "worker" }) => void)
  | undefined {
  const hook: unknown = Reflect.get(globalThis, "__CONVEX_EMBEDDED_DEBUG_LOG__");
  return typeof hook === "function"
    ? (event) => {
        hook(event);
      }
    : undefined;
}
