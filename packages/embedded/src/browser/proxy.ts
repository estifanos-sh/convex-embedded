import type {
  Runner,
  RunnerCall,
  RunnerPath,
  RunMutationOptions,
  RunOptions,
} from "../runtime/runner";
import { functionName } from "../runtime/service";
import { failed, type ConnectionFrame } from "../runtime/connection";
import type { ConvexEmbeddedRemoteOptions } from "../runtime/client";
import type { FunctionReference } from "../runtime/functions";
import { Signal } from "../lib/signal";
import { randomId } from "../lib/random";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import type {
  FieldRef,
  MergeField,
  MergeFieldKind,
  MergeFieldPort,
  MergeToken,
} from "../storage/types";
import { openNativeFieldBackend } from "../runtime/field";
import { Trace } from "../runtime/trace";
import {
  deserializeError,
  serializeError,
  type EmbeddedWorker,
  type EmbeddedWorkerSource,
  type RuntimeIdentity,
  type SerializedError,
  type WatchPatch,
  type WorkerRequest,
} from "./protocol";
import { workerResponse } from "./coordinator/protocol";
import { record } from "../lib/record";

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
  reject(error: unknown): void;
  request: WorkerRequest;
  resolve(value: unknown): void;
  timer: ReturnType<typeof setTimeout> | undefined;
  timeoutMs: number | undefined;
  timeoutPolicy: "fatal" | "reject" | undefined;
}

interface WatchCallbacks {
  callback(value: unknown): void;
  lastValue: unknown;
  onError(error: unknown): void;
  started: boolean;
  stopped: boolean;
}

type Frame = WorkerRequest extends infer R
  ? R extends WorkerRequest
    ? Omit<R, "id" | "runnerId">
    : never
  : never;

const DEFAULT_REQUEST_TIMEOUT_MS = 30_000;
const DEFAULT_INIT_TIMEOUT_MS = 15_000;
const DEFAULT_ACCEPTED_RESULT_TIMEOUT_MS = 300_000;
const DEFAULT_CLOSE_TIMEOUT_MS = 1_000;

const mutation = (request: WorkerRequest): boolean =>
  request.op === "call" && request.path === "mutation";

export class IndeterminateMutationError extends Error {
  constructor(message = "Mutation was accepted but its final result is indeterminate.") {
    super(message);
    this.name = "ConvexEmbeddedMutationIndeterminateError";
  }
}

/** The port over a worker: every method crosses as `invoke(path, args)` under its own path. */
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
  private readonly settlements = new Signal(false);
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
          const localConfigured = await this.request(
            {
              debug: init.debug ?? debugHook() !== undefined,
              identity: init.identity,
              op: "init",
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
              setup: init.setup,
              storagePath: init.storagePath,
              storageOwner,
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

  /**
   * One port call, answered by the leader's runner. The worker's result is what the path
   * declares: the frame around it was decoded, the value inside is the port's own. A mutation
   * that timed out is not rejected but fatal: the worker may have run it.
   */
  async invoke<P extends RunnerPath>(
    path: P,
    args: RunnerCall<P>["args"],
    onAccepted?: (this: void, mutationId: string) => void,
  ): Promise<RunnerCall<P>["result"]> {
    await this.ready;
    const result = await this.request(
      { args, op: "call", path },
      {
        onAccepted,
        timeoutMs: this.requestTimeoutMs,
        timeoutPolicy: path === "mutation" ? undefined : "reject",
      },
    );
    return result as RunnerCall<P>["result"];
  }

  readonly identity: Runner["identity"] = {
    read: () => this.invoke("identity.read", []),
    write: (identityKey) => this.invoke("identity.write", [identityKey]),
  };

  readonly remote = {
    identity: { read: () => this.invoke("remote.identity.read", []) },
    network: {
      write: async (online: boolean): Promise<void> => {
        await this.ready;
        await this.request(
          { online, op: "network" },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
    },
    scope: { write: () => this.invoke("remote.scope.write", []) },
  };

  readonly doc: NonNullable<Runner["doc"]> = {
    read: (table, id, field) => this.invoke("doc.read", [table, id, field]),
  };

  readonly merge: MergeFieldPort = {
    manifest: { read: (at) => this.invoke("merge.manifest.read", [at]) },
    change: {
      list: (at, page) => this.invoke("merge.change.list", [at, page]),
      cursor: (at) => this.invoke("merge.change.cursor", [at]),
    },
    field: (at) => new WorkerMergeField(this, at),
  };

  readonly field: NonNullable<Runner["field"]> = {
    open: (address, apply) =>
      openNativeFieldBackend(
        this.merge,
        address,
        apply,
        (listener) => this.changes.subscribe(listener),
        (listener) => this.settlements.subscribe(listener),
        (listener) =>
          this.connection.subscribe((frame) => {
            if (frame.replication?.status === "error") listener(frame.replication.error.message);
          }),
      ),
    settled: (rejected: boolean) => this.settlements.write(rejected),
  };

  readonly storage = {
    owner: {
      write: async (): Promise<void> => {
        await this.ready;
        await this.request(
          { op: "owner" },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        );
      },
    },
  };

  route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ) {
    return this.invoke("route", [functionName(ref), args, kind]);
  }

  query(ref: FunctionReference, args: Record<string, unknown> = {}, options: RunOptions = {}) {
    return this.invoke("query", [functionName(ref), args, { auth: options.auth }]);
  }

  mutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const name = functionName(ref);
    const generated = options.mutationId === undefined;
    return this.invoke(
      "mutation",
      [
        name,
        args,
        {
          auth: options.auth,
          mutationIsFresh: generated,
          mutationId: options.mutationId ?? `${this.runnerId}:${this.nextId}`,
          pushCall: { fn: name, rngSeed: randomId("rng") },
        },
      ],
      options.onAccepted,
    );
  }

  action(ref: FunctionReference, args: Record<string, unknown> = {}, options: RunOptions = {}) {
    return this.invoke("action", [
      functionName(ref),
      args,
      { allowInternal: options.allowInternal, auth: options.auth },
    ]);
  }

  upload(url: string, blob: Blob) {
    return this.invoke("upload", [url, blob]);
  }

  readonly devtools: Runner["devtools"] = {
    snapshot: () => this.invoke("devtools.snapshot", []),
    counts: (tables) => this.invoke("devtools.counts", [tables]),
    rows: (table, cursor, limit) => this.invoke("devtools.rows", [table, cursor, limit]),
    patch: (table, id, fields) => this.invoke("devtools.patch", [table, id, fields]),
    remove: (table, id) => this.invoke("devtools.remove", [table, id]),
    clear: () => this.invoke("devtools.clear", []),
  };

  /** Spans the worker forwards, published here while anyone listens. */
  readonly trace = new Trace("page", { observe: (observed) => this.observe(observed) });

  readonly changes = this.trace.commits;

  readonly connection = new Signal<ConnectionFrame>({});

  private observe(spans: boolean): void {
    void this.ready
      .then(() =>
        this.request(
          { op: "observe", spans },
          { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
        ),
      )
      .catch(() => undefined);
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
    const close = () =>
      this.request(
        { op: "watch.close", watchId },
        { timeoutMs: this.requestTimeoutMs, timeoutPolicy: "reject" },
      );
    void this.ready
      .then(async () => {
        if (watch.stopped || this.closed) return;
        watch.started = true;
        await this.request(
          { args, auth: options.auth, name: functionName(ref), op: "watch.open", watchId },
          {},
        );
        if (watch.stopped && !this.closed) await close().catch(() => undefined);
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
      void this.ready.then(close).catch(() => undefined);
    };
  }

  async close(): Promise<void> {
    if (this.closed) return;
    let graceful = false;
    try {
      await this.request({ op: "close" }, { allowClosed: true, timeoutMs: this.closeTimeoutMs });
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

  private request(
    frame: Frame,
    options: {
      allowClosed?: boolean;
      onAccepted?(this: void, mutationId: string): void;
      timeoutMs?: number;
      timeoutPolicy?: "fatal" | "reject";
    } = {},
  ): Promise<unknown> {
    if (!options.allowClosed) this.ensureOpen();
    return new Promise((resolve, reject) => {
      const request: WorkerRequest = { ...frame, id: this.nextId++, runnerId: this.runnerId };
      const pending: PendingRequest = {
        accepted: false,
        onAccepted: options.onAccepted,
        reject,
        request,
        resolve,
        timer: undefined,
        timeoutMs: options.timeoutMs,
        timeoutPolicy: options.timeoutPolicy,
      };
      this.pending.set(request.id, pending);
      pending.timer = this.requestTimeout(request.id);
      try {
        this.worker.postMessage(request);
      } catch (error) {
        if (pending.timer !== undefined) clearTimeout(pending.timer);
        this.pending.delete(request.id);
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
      if (mutation(current.request) && current.accepted) {
        this.rejectAcceptedMutation(id);
        return;
      }
      const { request } = current;
      const name = request.op === "call" ? request.path : request.op;
      const timeout = new Error(
        `ConvexEmbeddedClient worker request "${name}" timed out after ${current.timeoutMs}ms${request.op === "init" ? " without progress" : ""}.`,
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
      if (pending.request.op !== "init" || pending.timeoutMs === undefined) continue;
      if (pending.timer !== undefined) clearTimeout(pending.timer);
      pending.timer = this.requestTimeout(id);
    }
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
        mutation(pending.request) && pending.accepted ? new IndeterminateMutationError() : error,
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
    if (message === undefined) {
      const hook = debugHook();
      if (hook) {
        hook({ detail: event.data, phase: "worker:protocol:unknown-message", source: "worker" });
        console.warn("ConvexEmbeddedClient ignored unknown worker message.", message);
      }
      return;
    }
    switch (message.op) {
      case "result":
        return this.settle(message.id, message.error, message.result);
      case "accepted":
        return this.accept(message.id, message.mutationId);
      case "watch.value":
        return this.deliver(message.watchId, message.value);
      case "watch.patch":
        return this.patch(message.watchId, message.patch);
      case "watch.error": {
        const watch = this.watches.get(message.watchId);
        if (!watch?.stopped) watch?.onError(deserializeError(message.error));
        return;
      }
      case "debug":
        return debugHook()?.({ detail: message.detail, phase: message.phase, source: "worker" });
      case "span":
        return this.trace.publish(message.span);
      case "connection":
        // A local `starting` frame is the worker's open progress: the init watchdog re-arms on it.
        if (message.frame.local?.status === "starting") this.writeInitProgress();
        return this.connection.write(message.frame);
      case "settled":
        return this.settlements.write(message.rejected);
      case "auth":
        return this.answerAuth(message.authRequestId, message.forceRefreshToken);
      case "terminal":
        return this.dispose(deserializeError(message.error));
    }
  };

  private settle(id: number, error: SerializedError | undefined, result: unknown): void {
    const pending = this.pending.get(id);
    if (!pending) return;
    this.pending.delete(id);
    if (pending.timer !== undefined) clearTimeout(pending.timer);
    if (error) pending.reject(deserializeError(error));
    else pending.resolve(result);
  }

  private accept(id: number, mutationId: string): void {
    const pending = this.pending.get(id);
    if (!pending || !mutation(pending.request) || pending.accepted) return;
    if (pending.timer !== undefined) clearTimeout(pending.timer);
    pending.accepted = true;
    pending.onAccepted?.(mutationId);
    pending.timer = setTimeout(() => {
      this.rejectAcceptedMutation(id);
    }, this.acceptedResultTimeoutMs);
  }

  private deliver(watchId: number, value: unknown): void {
    const watch = this.watches.get(watchId);
    if (!watch || watch.stopped) return;
    watch.lastValue = value;
    watch.callback(value);
  }

  private patch(watchId: number, patch: WatchPatch): void {
    const watch = this.watches.get(watchId);
    if (!watch || watch.stopped) return;
    try {
      const value = applyWatchPatch(watch.lastValue, patch);
      watch.lastValue = value;
      watch.callback(value);
    } catch (error) {
      watch.onError(error);
    }
  }

  private answerAuth(authRequestId: number, forceRefreshToken: boolean): void {
    const answer = (frame: Frame) =>
      this.worker.postMessage({
        ...frame,
        id: this.nextId++,
        runnerId: this.runnerId,
      } satisfies WorkerRequest);
    void Promise.resolve()
      .then(async () => (await this.remoteAuth?.({ forceRefreshToken })) ?? null)
      .then(
        (token) => answer({ authRequestId, op: "auth", token }),
        (error) => answer({ authRequestId, error: serializeError(error), op: "auth" }),
      );
  }

  private readonly onWorkerError = (event: unknown): void => {
    const error = workerEventError(event);
    if (!this.closed) this.connection.write(failed(error));
    this.dispose(error);
  };

  private rejectAcceptedMutation(id: number): void {
    const pending = this.pending.get(id);
    if (!pending || !mutation(pending.request) || !pending.accepted) return;
    this.pending.delete(id);
    if (pending.timer !== undefined) clearTimeout(pending.timer);
    pending.reject(
      new IndeterminateMutationError(
        `Mutation was accepted but did not return a final result within ${this.acceptedResultTimeoutMs}ms.`,
      ),
    );
  }
}

/** One field's engine over the worker; the field travels first in every argument list. */
class WorkerMergeField implements MergeField {
  constructor(
    private readonly runner: WorkerRunner,
    private readonly at: FieldRef,
  ) {}

  has(): Promise<boolean> {
    return this.runner.invoke("merge.field.has", [this.at]);
  }

  read(request: string): Promise<string | undefined> {
    return this.runner.invoke("merge.field.read", [this.at, request]);
  }

  author(kind: MergeFieldKind, plan: string) {
    return this.runner.invoke("merge.field.author", [this.at, kind, plan]);
  }

  visibility(kind: MergeFieldKind, targetGroupId: MergeToken, visible: boolean) {
    return this.runner.invoke("merge.field.visibility", [this.at, kind, targetGroupId, visible]);
  }
}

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
