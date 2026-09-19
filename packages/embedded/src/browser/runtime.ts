import type { ConvexModules } from "../runtime/client";
import { startRemoteLoop } from "../runtime/replicate";
import { openCandidate } from "../storage/candidate";
import type {
  DiagnosticEventListener,
  EmbeddedRemoteEvent,
  EmbeddedRuntimeDegradation,
  EmbeddedRuntimeEvent,
  EmbeddedRuntimePhase,
} from "../runtime/events";
import { errorMessage, isRemoteDeploymentMismatch } from "../lib/error";
import { createRunner, type Runner } from "../runtime/runner";
import { validateLocalSetup } from "../local/internal";
import {
  consumeRemoteTick,
  remotePendingIsEmpty,
  remotePendingOwesPull,
  REMOTE_PULL_DIAGNOSTIC_ERROR,
  remoteTickHasLiveness,
} from "../runtime/rev";
import type {
  RemoteStartOptions,
  RemotePending,
  RemoteMutationSettlement,
  RemoteTick,
  RemoteTransportHost,
  RemoteTransportIngress,
  StoreSchema,
} from "../storage/types";
import { getTimerTime } from "../lib/time";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { loadWasmModule, PthreadRegistry, type WasmSource } from "./artifact";
import { LaneWork, remoteTickChangesStore, type StoreRecovery } from "./recovery";
import { OpfsDirectory, registerTursoFiles } from "./opfs";
import {
  deserializeError,
  type EmbeddedWorker,
  WorkerCommand,
  WorkerEvent,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";
import { WasmStore } from "./store";
import { readUploadToken } from "../runtime/upload";
import { remoteConfigKey } from "./remote";
declare const self: {
  close?: () => void;
  onmessage: ((event: { data: unknown; ports?: EmbeddedWorker[] }) => void) | null;
  postMessage?(message: unknown): void;
};

/**
 * One value for the socket lifecycle, so a teardown assigns a whole state instead of clearing a
 * subset of flags. `remoteNetworkOnline` stays outside it because a device property outlives any
 * one connection, and `refusedSocket` names a socket left standing by the transport that holds it.
 */
export type RemoteSocketState =
  | { kind: "idle" }
  | { kind: "open" }
  | { kind: "invalidated"; refusedSocket: boolean };

export interface WorkerState {
  eventStop?: () => void;
  emit?: DiagnosticEventListener;
  emitRemote?: (
    event: EmbeddedRemoteEvent,
    settlements: readonly RemoteMutationSettlement[],
  ) => void;
  opfs: OpfsDirectory;
  runner: Runner;
  remote: WorkerRemote;
  closed?: boolean;
  abandoned?: boolean;
  store: WasmStore;
  stops: Map<number, () => void>;
  storageBindingId?: string;
  pthreads?: PthreadRegistry;
  recovery?: StoreRecovery;
}

type RemoteInit = NonNullable<Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>["remote"]>;
type Post = (message: WorkerResponse) => void;

interface RemoteAuthPending {
  reject(error: unknown): void;
  resolve(token: string | null): void;
}

const STORAGE_WAIT_NOTICE_MS = 3_000;

export type RuntimeEventSink = (event: EmbeddedRuntimeEvent) => void;

const RUNTIME_PHASE_BY_DEBUG: Record<string, EmbeddedRuntimePhase> = {
  "worker:opfs:register:start": "opfs-register",
  "worker:wasm:load:start": "wasm-load",
  "worker:store:open:start": "store-open",
  "worker:store:setup:start": "store-setup",
  "worker:store:wal-write:start": "store-wal-write",
};

function runtimeEventFromDebug(phase: string, detail: unknown): EmbeddedRuntimeEvent | undefined {
  const mapped = RUNTIME_PHASE_BY_DEBUG[phase];
  if (mapped) return { at: getTimerTime(), phase: mapped, type: "runtime" };
  if (phase === "worker:opfs:acquire:retry" || phase === "worker:opfs:acquire:reclaimed") {
    const record = (detail ?? {}) as { attempt?: number; waitedMs?: number };
    return {
      at: getTimerTime(),
      attempt: record.attempt,
      degradation:
        phase === "worker:opfs:acquire:retry" ? "opfs-acquire-retry" : "opfs-acquire-reclaimed",
      type: "runtime",
      waitedMs: record.waitedMs,
    };
  }
  if (phase === "worker:storage:temporary") {
    const record = (detail ?? {}) as { error?: string };
    return runtimeDegradation("temporary-storage", { error: record.error });
  }
  if (phase === "worker:wasm:thread:error" || phase === "worker:wasm:thread:messageerror") {
    const record = (detail ?? {}) as { message?: string };
    return runtimeDegradation("failed", {
      error: record.message ?? "embedded storage worker thread crashed",
    });
  }
  return undefined;
}

function runtimeDegradation(
  degradation: EmbeddedRuntimeDegradation,
  detail: { error?: string; waitedMs?: number } = {},
): EmbeddedRuntimeEvent {
  return {
    at: getTimerTime(),
    degradation,
    error: detail.error,
    type: "runtime",
    waitedMs: detail.waitedMs,
  };
}

export async function initFromMessage(
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>,
  postResponse: (message: WorkerResponse) => void = post,
  options: { events?: boolean; remote?: boolean } = {},
): Promise<WorkerState> {
  postDebug(request.debug, "worker:bundle:import:start", undefined, postResponse);
  const embedded = await importEmbeddedBundle();
  postDebug(
    request.debug,
    "worker:bundle:import:done",
    {
      modules: Object.keys(embedded.modules),
    },
    postResponse,
  );
  await validateBrowserSetup(
    request.setup,
    request.identity?.moduleGraphHash,
    embedded.localModules,
  );
  const runtimeStoreSchema =
    request.setup === undefined
      ? embedded.embeddedSchema.runtimeStoreSchema
      : {
          ...embedded.embeddedSchema.runtimeStoreSchema,
          setupHash: `${request.setup.reference}\u0000${request.setup.graphHash}`,
        };
  const state = await initRuntime({
    debug: request.debug,
    emit:
      options.events === false
        ? undefined
        : (event) => postResponse({ event, op: WorkerEvent.Event }),
    emitRemote:
      options.events === false
        ? undefined
        : (event, settlements) =>
            postResponse({
              event,
              op: WorkerEvent.Event,
              ...(settlements.length === 0 ? {} : { settlements: [...settlements] }),
            }),
    localModules: embedded.localModules,
    modules: embedded.modules,
    manifest: embedded.embeddedManifest,
    moduleGraphHash: request.identity?.moduleGraphHash,
    onRuntimeEvent: (event) => postResponse({ event, op: WorkerEvent.Event }),
    setupSchema: runtimeStoreSchema,
    setup: request.setup,
    storagePath: request.storagePath,
    temporaryStoragePath: `:memory:${request.storagePath}`,
    storeSchema: runtimeStoreSchema,
    remote: request.remote !== undefined,
  });
  if (request.remote && options.remote !== false) {
    postResponse({
      event: { at: getTimerTime(), phase: "remote-attach", type: "runtime" },
      op: WorkerEvent.Event,
    });
    state.remote.ready = state.remote.ensure(request.remote, request.debug, postResponse);
  }
  return state;
}

async function importEmbeddedBundle(): Promise<typeof import("virtual:convex-embedded")> {
  try {
    const browserWindow = (
      globalThis as typeof globalThis & {
        window?: { __convexAllowFunctionsInBrowser?: boolean };
      }
    ).window;
    if (browserWindow) browserWindow.__convexAllowFunctionsInBrowser = true;
    return await import("virtual:convex-embedded");
  } catch (cause) {
    throw Object.assign(
      new Error(
        "ConvexEmbeddedClient requires the @estifanos-sh/convex-embedded Vite or unplugin adapter so the browser worker can load your Convex schema and functions.",
      ),
      { cause },
    );
  }
}

async function validateBrowserSetup(
  setup: { graphHash: string; reference: string } | undefined,
  moduleGraphHash: string | undefined,
  localModules: import("../runtime/runner").LocalModuleMap,
): Promise<void> {
  if (setup === undefined) return;
  if (setup.graphHash !== moduleGraphHash) {
    throw new Error("Candidate setup graph identity does not match the worker runtime.");
  }
  await validateLocalSetup(setup, localModules, "local");
}

interface RemoteEventDetail {
  attempt?: number;
  durationMs?: number;
  wakeCount?: number;
  localProgressWakeCount?: number;
  error?: unknown;
  foreground?: { actorQueueDepth: number; actorQueueMs: number };
  generation?: number;
  nextRunIn?: number;
  tick?: RemoteTick;
}

/**
 * The worker's side of hosted replication: one socket lifecycle, one start/backoff schedule,
 * one event generation, and the one derivation of the replication status it reports. Every
 * tick, whether the actor observed it or the pull loop returned it, lands here first and is then
 * described from this state alone: the pull diagnostic, the network hint, the socket, and the
 * actor's own `pending` snapshot.
 */
export class WorkerRemote {
  stop?: () => void;
  wake?: (immediate?: boolean) => void;
  reset?: () => Promise<void>;
  ready?: Promise<void>;
  key?: string;
  transport?: RemoteTransportHost;
  socket: RemoteSocketState = { kind: "idle" };
  eventGeneration = 0;
  eventSequence = 0;
  pending?: RemotePending;
  event?: EmbeddedRemoteEvent;
  networkOnline?: boolean;
  pullWork?: LaneWork;
  pullDiagnostic?: string;
  storeChanged?: boolean;
  private startWake?: () => void;
  private startImmediate = false;
  private startAttempt = 0;
  private startTimer?: ReturnType<typeof setTimeout>;
  private transportWakeCancel?: () => void;
  private authPending?: Map<number, RemoteAuthPending>;
  private authRequestId = 0;

  constructor(private readonly host: WorkerState) {}

  /** Whether a start retry is scheduled. */
  get retrying(): boolean {
    return this.startTimer !== undefined;
  }

  /** Whether a start is scheduled, running, or looping. */
  get active(): boolean {
    return (
      this.key !== undefined ||
      this.ready !== undefined ||
      this.startTimer !== undefined ||
      this.stop !== undefined
    );
  }

  ensure(remote: RemoteInit, debug: boolean | undefined, post: Post): Promise<void> {
    const host = this.host;
    this.reset ??= async () => {
      await this.close();
      if (host.closed) return;
      await this.ensure(remote, debug, post);
    };
    const key = remoteConfigKey(remote);
    if (this.key !== undefined && this.key !== key) {
      throw new Error(
        "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
      );
    }
    this.key = key;
    this.startWake = () => {
      this.startAttempt = 0;
      if (this.startTimer !== undefined) {
        clearTimeout(this.startTimer);
        this.startTimer = undefined;
      }
      if (this.ready) {
        this.startImmediate = true;
        return;
      }
      void this.ensure(remote, debug, post);
    };
    if (this.ready) return this.ready;
    let ready: Promise<void> | undefined;
    ready = (async () => {
      if (host.closed) return;
      const eventGeneration = this.eventGeneration + 1;
      this.eventGeneration = eventGeneration;
      this.eventSequence = 0;
      this.socket = { kind: "idle" };
      this.networkOnline ??= true;
      this.pending = undefined;
      const recoveryGeneration = host.recovery?.remoteGeneration ?? 0;
      const stale = () =>
        this.eventGeneration !== eventGeneration ||
        (host.recovery?.remoteGeneration ?? 0) !== recoveryGeneration;
      postDebug(debug, "worker:remote:start", undefined, post);
      this.emit(this.networkOnline === false ? "offline" : "starting", {
        generation: eventGeneration,
      });
      try {
        await this.start(remote, debug, post, eventGeneration);
        if (stale()) return;
        this.startAttempt = 0;
        this.emit("started", { generation: eventGeneration });
      } catch (error) {
        if (stale()) return;
        postDebug(debug, "worker:remote:error", describeError(error), post);
        if (ready !== undefined && this.ready === ready) this.ready = undefined;
        const cancelWake = this.transportWakeCancel;
        cancelWake?.();
        await host.store.remote?.close().catch(() => undefined);
        cancelWake?.();
        if (stale()) return;
        const terminal = this.mismatch(error);
        const nextRunIn =
          terminal || this.networkOnline === false ? undefined : this.schedule(remote, debug, post);
        const status = terminal ? "error" : this.networkOnline === false ? "offline" : "starting";
        this.emit(status, { error, generation: eventGeneration, nextRunIn });
      }
    })();
    ready.catch(() => undefined);
    this.ready = ready;
    return ready;
  }

  private async start(
    remote: RemoteInit,
    debug: boolean | undefined,
    post: Post,
    eventGeneration: number,
  ): Promise<void> {
    const host = this.host;
    if (!host.store.remote) {
      throw new Error("Browser remote replication requires a WASM artifact with remote support.");
    }
    this.rejectAuth(new Error("Browser remote replication restarting."));
    const pendingAuth = new Map<number, RemoteAuthPending>();
    this.authPending = pendingAuth;
    const auth: RemoteStartOptions["auth"] | undefined = remote.authFetchToken
      ? ({ forceRefreshToken }) =>
          new Promise<string | null>((resolve, reject) => {
            if (this.authPending !== pendingAuth) {
              reject(new Error("Browser remote replication auth request is stale."));
              return;
            }
            const authRequestId = ++this.authRequestId;
            pendingAuth.set(authRequestId, { reject, resolve });
            post({ authRequestId, forceRefreshToken, op: WorkerEvent.AuthTokenRequest });
          })
      : undefined;

    postDebug(debug, "worker:remote:store-start:before", undefined, post);
    const generation = host.recovery?.remoteGeneration ?? 0;
    const stale = () =>
      this.eventGeneration !== eventGeneration ||
      (host.recovery?.remoteGeneration ?? 0) !== generation;
    const ingress = host.store.remoteIngress;
    if (!ingress) {
      throw new Error(
        "Browser remote replication requires a WASM artifact with transport ingress support.",
      );
    }
    const transport = createRemoteTransport(
      remote.operationTimeoutMs ?? 30_000,
      (phase, detail) => postDebug(debug, phase, detail, post),
      ingress,
      () => this.wake?.(),
      (url, blob) => host.runner.upload(url, blob),
      () => host.recovery?.transportActive(generation),
      () => host.recovery?.progress(generation, "push"),
      (connected) => this.connection.write(connected, eventGeneration),
    );
    this.transport = transport;
    this.transportWakeCancel = () => cancelRemoteTransportWake(transport);
    if (!host.store.remoteRun) {
      throw new Error(
        "Browser remote replication requires a WASM artifact that exports remoteRun.",
      );
    }
    this.pullWork = new LaneWork(() => host.recovery, "pull");
    this.pullDiagnostic = undefined;
    await host.store.remote.start({
      auth,
      convexClientHeader: remote.convexClientHeader,
      moduleGraphHash: remote.moduleGraphHash,
      operationTimeoutMs: remote.operationTimeoutMs,
      contractId: remote.contractId,
      receiveTimeoutMs: remote.receiveTimeoutMs,
      schemaHash: remote.schemaHash,
      transport,
      notify: (tick) => this.observe(tick, eventGeneration),
      storeChanged: () => {
        this.storeChanged = true;
        host.recovery?.onStoreChange();
      },
      url: remote.url,
    });
    if (stale()) return;
    void host.store.remoteRun().catch((error: unknown) => {
      if (stale()) return;
      this.error(error);
    });
    if (!host.store.remote.identity) {
      throw new Error("Browser remote replication requires identity negotiation support.");
    }
    const disarm = host.recovery?.arm("remote-start");
    try {
      await host.store.remote.identity();
      if (stale()) return;
      await host.runner.remote?.scope.write();
    } finally {
      disarm?.();
    }
    if (stale()) return;
    postDebug(debug, "worker:remote:store-start:after", undefined, post);

    postDebug(debug, "worker:remote:loop:start", undefined, post);
    this.stop = this.loop(
      (phase, detail) => postDebug(debug, phase, detail, post),
      eventGeneration,
    );
  }

  private schedule(remote: RemoteInit, debug: boolean | undefined, post: Post): number | undefined {
    if (this.host.closed || this.startTimer !== undefined) return undefined;
    const attempt = ++this.startAttempt;
    const immediate = this.startImmediate;
    this.startImmediate = false;
    const delayMs = immediate ? 0 : Math.min(30_000, 500 * 2 ** Math.min(attempt - 1, 6));
    this.startTimer = setTimeout(() => {
      this.startTimer = undefined;
      void this.ensure(remote, debug, post);
    }, delayMs);
    return delayMs;
  }

  /** Tears the replication down; `closeRemote: false` leaves the store's remote for the caller. */
  async close(closeRemote = true): Promise<void> {
    if (this.startTimer !== undefined) {
      clearTimeout(this.startTimer);
      this.startTimer = undefined;
    }
    const transport = this.transport;
    const cancelWake =
      this.transportWakeCancel ??
      (transport === undefined ? undefined : () => cancelRemoteTransportWake(transport));
    this.transportWakeCancel = cancelWake;
    const stop = this.stop;
    this.stop = undefined;
    stop?.();
    cancelWake?.();
    this.eventGeneration += 1;
    this.eventSequence = 0;
    this.socket = { kind: "idle" };
    this.pending = undefined;
    this.ready = undefined;
    this.startAttempt = 0;
    this.startImmediate = false;
    this.startWake = undefined;
    this.key = undefined;
    this.wake = undefined;
    this.transport = undefined;
    this.pullWork = undefined;
    this.pullDiagnostic = undefined;
    this.storeChanged = undefined;
    this.rejectAuth(new Error("Browser remote replication closed."));
    if (closeRemote) await this.host.store.remote?.close().catch(() => undefined);
    cancelWake?.();
  }

  readonly network = {
    write: (online: boolean): void => {
      const wasOnline = this.networkOnline;
      this.networkOnline = online;
      if (!online) {
        this.socket = { kind: "invalidated", refusedSocket: this.refused };
        if (wasOnline !== false && this.wake !== undefined && this.transport !== undefined) {
          void this.transport.close();
        }
        this.emit("offline");
        this.wake?.(false);
        return;
      }
      if (this.refused) {
        this.socket = { kind: "invalidated", refusedSocket: false };
        void this.transport?.close();
      }
      this.emit("starting");
      if (this.wake) this.wake(true);
      else this.startWake?.();
    },
  };

  readonly connection = {
    write: (connected: boolean, generation: number): void => {
      if (generation !== this.eventGeneration) return;
      if (connected && this.networkOnline === false) {
        if (this.socket.kind !== "invalidated") {
          this.socket = { kind: "invalidated", refusedSocket: false };
          void this.transport?.close();
          return;
        }
        this.socket = { kind: "invalidated", refusedSocket: true };
        return;
      }
      if (this.open === connected) return;
      this.socket = connected ? { kind: "open" } : { kind: "idle" };
      this.emit(connected ? "connected" : "offline", { generation });
    },
  };

  readonly auth = {
    pending: (authRequestId: number): boolean => this.authPending?.has(authRequestId) === true,
    result: (
      request: Extract<WorkerRequest, { op: typeof WorkerCommand.AuthTokenResult }>,
    ): void => {
      const pending = this.authPending?.get(request.authRequestId);
      if (!pending) return;
      this.authPending?.delete(request.authRequestId);
      if (request.error) pending.reject(deserializeError(request.error));
      else pending.resolve(request.token ?? null);
    },
  };

  private get open(): boolean {
    return this.socket.kind === "open";
  }

  private get refused(): boolean {
    return this.socket.kind === "invalidated" && this.socket.refusedSocket;
  }

  private rejectAuth(error: unknown): void {
    const pending = this.authPending;
    if (!pending) return;
    this.authPending = undefined;
    for (const request of pending.values()) request.reject(error);
    pending.clear();
  }

  private mismatch(error: unknown): boolean {
    if (!isRemoteDeploymentMismatch(error)) return false;
    this.host.emit?.(runtimeDegradation("deployment-mismatch", { error: errorMessage(error) }));
    return true;
  }

  emit(status: EmbeddedRemoteEvent["status"], detail: RemoteEventDetail = {}): void {
    const generation = detail.generation ?? this.eventGeneration;
    if (generation !== this.eventGeneration) return;
    const refused =
      this.networkOnline === false &&
      (status === "connected" || status === "tick" || status === "idle" || status === "starting");
    if (refused && detail.tick === undefined) return;
    const reported = refused ? "offline" : status;
    const sequence = ++this.eventSequence;
    const now = getTimerTime();
    const settlements = detail.tick?.settlements ?? [];
    const tick =
      detail.tick === undefined
        ? undefined
        : (() => {
            const { settlements: _settlements, ...diagnosticTick } = detail.tick!;
            return {
              ...diagnosticTick,
              retainedRevisions: diagnosticTick.retainedRevisions.length,
            };
          })();
    const event: EmbeddedRemoteEvent = {
      at: now,
      attempt: detail.attempt ?? 0,
      ...(detail.durationMs === undefined ? {} : { durationMs: detail.durationMs }),
      ...(detail.error === undefined ? {} : { error: errorMessage(detail.error) }),
      ...(detail.wakeCount === undefined ? {} : { wakeCount: detail.wakeCount }),
      ...(detail.localProgressWakeCount === undefined
        ? {}
        : { localProgressWakeCount: detail.localProgressWakeCount }),
      foreground: detail.foreground,
      generation,
      nextRunAt: detail.nextRunIn === undefined ? undefined : now + detail.nextRunIn,
      status: reported,
      sequence,
      tick,
      type: "remote",
      storageBindingId: this.host.storageBindingId,
    };
    this.event = event;
    if (this.host.emitRemote) this.host.emitRemote(event, settlements);
    else this.host.emit?.(event);
  }

  error(error: unknown): void {
    this.emit("error", { error });
  }

  private apply(tick: RemoteTick): void {
    const host = this.host;
    this.consume(tick);
    if (!this.storeChanged && remoteTickChangesStore(tick)) host.recovery?.onStoreChange();
    if (tick.pending !== undefined) this.pending = tick.pending;
    if (tick.pullSnapshots > 0) this.pullDiagnostic = undefined;
    if (tick.pullDiagnostics > 0)
      this.pullDiagnostic = tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR;
    if (remoteTickHasLiveness(tick)) {
      host.recovery?.progress(host.recovery.remoteGeneration, "pull");
    }
    this.arm();
  }

  observe(tick: RemoteTick, eventGeneration: number): void {
    if (eventGeneration !== this.eventGeneration) return;
    this.apply(tick);
    this.emit(this.status(), {
      generation: eventGeneration,
      tick,
      ...(this.pullDiagnostic === undefined ? {} : { error: new Error(this.pullDiagnostic) }),
    });
  }

  // A loop `event` contributes only the lifecycle facts state cannot hold — that the loop
  // started, closed, went offline, or failed — never a competing answer to "is there work left".
  private status(event?: EmbeddedRemoteEvent): EmbeddedRemoteEvent["status"] {
    if (event?.status === "error") {
      return event.tick === undefined && event.nextRunAt !== undefined ? "starting" : "error";
    }
    if (event?.status === "started" || event?.status === "closed" || event?.status === "offline") {
      return event.status;
    }
    if (this.pullDiagnostic !== undefined) return "error";
    if (this.networkOnline === false) return "offline";
    if (!this.open) return "starting";
    return remotePendingIsEmpty(this.pending) ? "idle" : "tick";
  }

  private arm(): void {
    this.pullWork?.sync(
      this.networkOnline !== false && remotePendingOwesPull(this.pending, this.pullDiagnostic),
    );
  }

  loop(
    debug: (phase: string, detail?: unknown) => void = () => undefined,
    eventGeneration: number = this.eventGeneration,
  ): () => void {
    const host = this.host;
    const remote = host.store.remote;
    if (!remote) {
      throw new Error("Browser remote replication requires a WASM artifact with remote support.");
    }
    if (!remote.pull) {
      throw new Error(
        "Browser remote replication requires a WASM artifact that exports remotePull.",
      );
    }
    this.pullWork ??= new LaneWork(() => host.recovery, "pull");
    let stopped = false;
    let torndown = false;
    const teardown = (): void => {
      if (torndown) return;
      torndown = true;
      stopped = true;
      localStop?.();
      this.pullWork?.sync(false);
      if (this.wake === wake) this.wake = undefined;
    };
    const control = startRemoteLoop(
      remote,
      host.runner,
      async () => undefined,
      (event, tick) => {
        if (event.type !== "remote") return;
        if (tick !== undefined) this.apply(tick);
        this.emit(this.status(event), {
          attempt: event.attempt,
          error: event.error === undefined ? undefined : new Error(event.error),
          generation: eventGeneration,
          wakeCount: event.wakeCount,
          localProgressWakeCount: event.localProgressWakeCount,
          nextRunIn: event.nextRunAt === undefined ? undefined : event.nextRunAt - getTimerTime(),
          tick,
        });
      },
      undefined,
      {
        fresh: () => eventGeneration === this.eventGeneration,
        lifecycle: {
          active: () => host.recovery?.onRemoteActive(),
          settled: () => {
            host.recovery?.onRemoteSettled();
            this.arm();
          },
        },
        paused: () => stopped || this.networkOnline === false,
        terminal: (error) => {
          if (!this.mismatch(error)) return false;
          teardown();
          return true;
        },
      },
    );
    const wake = (immediate = false): void => {
      if (stopped || this.networkOnline === false) return;
      control.wake(immediate);
    };
    this.wake = wake;
    const localStop = host.runner.events?.subscribe((event) => {
      if (event.type !== "data" || event.source !== "local") return;
      this.pending = undefined;
      this.arm();
      this.emit(this.status(), { generation: eventGeneration });
    });
    if (this.socket.kind === "invalidated") {
      this.socket = { kind: "idle" };
      void this.transport?.close();
      wake(this.networkOnline !== false);
    }
    return () => {
      debug("worker:remote:loop:stop");
      teardown();
      control.stop();
    };
  }

  consume(tick: RemoteTick): void {
    consumeRemoteTick(tick, this.host.runner, (event) => this.host.emit?.(event));
  }
}

export async function transferRemoteUpload(
  args: { uploadUrl: string; bytes: Uint8Array; contentType?: string },
  handleUpload: (url: string, blob: Blob) => Promise<{ storageId: string }>,
  fetchImpl: typeof globalThis.fetch = globalThis.fetch.bind(globalThis),
): Promise<{ storageId: string }> {
  const { uploadUrl, bytes, contentType } = args;
  const owned = new Uint8Array(bytes.byteLength);
  owned.set(bytes);
  const blob = new Blob([owned], contentType ? { type: contentType } : undefined);
  if (readUploadToken(uploadUrl) !== undefined) {
    return handleUpload(uploadUrl, blob);
  }
  const response = await fetchImpl(uploadUrl, {
    body: blob,
    headers: contentType ? { "content-type": contentType } : undefined,
    method: "POST",
    signal: AbortSignal.timeout(60_000),
  });
  const body = await response.text();
  if (!response.ok) {
    throw new Error(`upload POST failed with status ${response.status}: ${body}`);
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(body);
  } catch (cause) {
    throw Object.assign(new Error("upload response was not JSON"), { cause });
  }
  const storageId =
    parsed && typeof parsed === "object"
      ? (parsed as { storageId?: unknown }).storageId
      : undefined;
  if (typeof storageId !== "string") {
    throw new Error("upload response missing storageId");
  }
  return { storageId };
}

const REMOTE_TRANSPORT_INPUT_ERROR = "websocket transport input limit exceeded";
const remoteTransportWakeCancellation = new WeakMap<RemoteTransportHost, () => void>();

function cancelRemoteTransportWake(transport: RemoteTransportHost | undefined): void {
  if (transport !== undefined) remoteTransportWakeCancellation.get(transport)?.();
}

export function createRemoteTransport(
  connectTimeoutMs: number,
  debug: (phase: string, detail?: unknown) => void,
  ingress: RemoteTransportIngress,
  onWake: () => void = () => undefined,
  handleUpload: (url: string, blob: Blob) => Promise<{ storageId: string }>,
  onTransportActivity: () => void = () => undefined,
  onLaneProgress: () => void = () => undefined,
  onConnectionChange: (connected: boolean) => void = () => undefined,
): RemoteTransportHost {
  let socket: WebSocket | undefined;
  let generation = 0;
  let wakeTimer: ReturnType<typeof setTimeout> | undefined;
  let wakeGeneration = 0;
  let pendingConnectReject: ((error: Error) => void) | undefined;

  const closeSocket = (current: WebSocket, code?: number, reason?: string): void => {
    const close = () => {
      current.onopen = null;
      try {
        current.close(code, reason);
      } catch {}
    };
    current.onclose = null;
    current.onerror = null;
    current.onmessage = null;
    if (current.readyState === WebSocket.CONNECTING) {
      current.onopen = close;
    } else {
      close();
    }
  };

  const closed = (reason: string) => {
    ingress.closed(reason);
    onWake();
  };

  const failInput = (reason: string) => {
    debug("worker:remote:transport:protocol-error", { reason });
    generation += 1;
    const current = socket;
    socket = undefined;
    onConnectionChange(false);
    if (current) closeSocket(current, 4009, "invalid server message");
    closed(reason);
  };

  const transport: RemoteTransportHost = {
    armWake: ({ delayMs }) => {
      if (wakeTimer !== undefined) clearTimeout(wakeTimer);
      const armGeneration = ++wakeGeneration;
      wakeTimer = setTimeout(() => {
        if (wakeGeneration !== armGeneration) return;
        wakeTimer = undefined;
        ingress.wake();
      }, delayMs);
    },
    close: async () => {
      debug("worker:remote:transport:close");
      generation += 1;
      const rejectPending = pendingConnectReject;
      pendingConnectReject = undefined;
      const current = socket;
      socket = undefined;
      onConnectionChange(false);
      if (current) closeSocket(current);
      rejectPending?.(new Error("websocket closed during connect"));
      closed("client closed");
    },
    connect: ({ url }) =>
      new Promise<void>((resolve, reject) => {
        debug("worker:remote:transport:connect:start", { url });
        generation += 1;
        const socketGeneration = generation;
        const rejectPrevious = pendingConnectReject;
        pendingConnectReject = undefined;
        const previous = socket;
        if (previous) closeSocket(previous);
        rejectPrevious?.(new Error("websocket connect superseded"));
        const current = new WebSocket(url);
        let settled = false;
        const live = () => socket === current && generation === socketGeneration;
        const timer = setTimeout(() => {
          if (!live()) return;
          socket = undefined;
          onConnectionChange(false);
          rejectOnce(new Error(`websocket connect timed out after ${connectTimeoutMs}ms`));
          closeSocket(current);
        }, connectTimeoutMs);
        const resolveOnce = () => {
          if (settled) return;
          settled = true;
          if (pendingConnectReject === rejectOnce) pendingConnectReject = undefined;
          clearTimeout(timer);
          debug("worker:remote:transport:connect:open", { url });
          resolve();
        };
        const rejectOnce = (error: Error) => {
          if (settled) return;
          settled = true;
          if (pendingConnectReject === rejectOnce) pendingConnectReject = undefined;
          clearTimeout(timer);
          debug("worker:remote:transport:connect:error", { message: error.message, url });
          reject(error);
        };
        pendingConnectReject = rejectOnce;
        socket = current;
        current.onopen = () => {
          if (!live()) return;
          onConnectionChange(true);
          onTransportActivity();
          resolveOnce();
        };
        current.onerror = () => {
          if (!live()) return;
          onConnectionChange(false);
          debug("worker:remote:transport:error");
          if (!settled) {
            rejectOnce(new Error("websocket error"));
            return;
          }
          closed("websocket error");
        };
        current.onclose = (event) => {
          if (!live()) return;
          onConnectionChange(false);
          debug("worker:remote:transport:closed", {
            code: event.code,
            reason: event.reason,
            wasClean: event.wasClean,
          });
          socket = undefined;
          rejectOnce(new Error(event.reason || `websocket closed with code ${event.code}`));
          closed(event.reason || `websocket closed with code ${event.code}`);
        };
        current.onmessage = (event) => {
          if (!live()) return;
          if (typeof event.data === "string") {
            debug("worker:remote:transport:message", { bytes: event.data.length });
            onTransportActivity();
            if (ingress.frame(event.data)) onWake();
            else failInput(REMOTE_TRANSPORT_INPUT_ERROR);
          }
        };
      }),
    monotonicMs: getTimerTime,
    nowMs: getTimerTime,
    runStoreJob: () => undefined,
    send: async ({ message }) => {
      if (!socket || socket.readyState !== WebSocket.OPEN) {
        throw new Error("websocket is not connected");
      }
      try {
        debug("worker:remote:transport:send", { bytes: message.length });
        socket.send(message);
        onTransportActivity();
      } catch (cause) {
        throw Object.assign(new Error("websocket send failed"), { cause });
      }
    },
    sleep: ({ timeoutMs }) =>
      new Promise<void>((resolve) => {
        setTimeout(resolve, timeoutMs);
      }),
    upload: async ({ uploadUrl, bytes, contentType }) => {
      debug("worker:remote:transport:upload", { bytes: bytes.byteLength });
      onLaneProgress();
      const uploaded = await transferRemoteUpload({ bytes, contentType, uploadUrl }, handleUpload);
      onLaneProgress();
      return uploaded;
    },
  };
  remoteTransportWakeCancellation.set(transport, () => {
    wakeGeneration += 1;
    if (wakeTimer !== undefined) {
      clearTimeout(wakeTimer);
      wakeTimer = undefined;
    }
  });
  return transport;
}

export async function initRuntime(options: {
  debug?: boolean;
  emit?: DiagnosticEventListener;
  emitRemote?: (
    event: EmbeddedRemoteEvent,
    settlements: readonly RemoteMutationSettlement[],
  ) => void;
  localModules?: import("../runtime/runner").LocalModuleMap;
  modules: ConvexModules;
  manifest?: import("../runtime/runner").RuntimeFunctionManifest;
  moduleGraphHash?: string;
  onDebug?: (phase: string, detail?: unknown) => void;
  onRuntimeEvent?: RuntimeEventSink;
  setupSchema: StoreSchema;
  setup?: { graphHash: string; reference: string };
  remote?: boolean;
  storageWaitNoticeMs?: number;
  storagePath: string;
  temporaryStoragePath?: string;
  storeSchema: StoreSchema;
  wasm?: WasmSource;
}): Promise<WorkerState> {
  const runtimeEvent = options.onRuntimeEvent;
  const holder: { state?: WorkerState } = {};
  const debug = (phase: string, detail?: unknown): void => {
    postDebug(options.debug, phase, detail);
    options.onDebug?.(phase, detail);
    if (runtimeEvent) {
      const event = runtimeEventFromDebug(phase, detail);
      if (event) runtimeEvent(event);
    }
  };
  const instanceDebug =
    (generation: number) =>
    (phase: string, detail?: unknown): void => {
      if (phase === "worker:wasm:thread:error" || phase === "worker:wasm:thread:messageerror") {
        holder.state?.recovery?.reportThreadError(generation);
      }
      debug(phase, detail);
    };
  const openStartedAt = getTimerTime();
  const slowOpenTimer = runtimeEvent
    ? setTimeout(() => {
        runtimeEvent(runtimeDegradation("slow-open", { waitedMs: getTimerTime() - openStartedAt }));
      }, options.storageWaitNoticeMs ?? STORAGE_WAIT_NOTICE_MS)
    : undefined;
  const opfs = new OpfsDirectory((phase, detail) => debug(phase, detail));
  let store: WasmStore | undefined;
  try {
    const opened = await openStoreInstance(opfs, {
      debug: instanceDebug(0),
      storagePath: options.storagePath,
      temporaryStoragePath: options.temporaryStoragePath,
      wasm: options.wasm,
    });
    store = opened.store;
    const runnerOptions = {
      deferNotify: (run: () => void) => {
        setTimeout(run, 0);
      },
      emit: options.emit,
      localModules: options.localModules,
      moduleGraphHash: options.moduleGraphHash,
      manifest: options.manifest,
      remote: options.remote,
    };
    let runner: Runner;
    runtimeEvent?.({ at: getTimerTime(), phase: "store-setup", type: "runtime" });
    if (options.setup !== undefined && options.setup.graphHash !== options.moduleGraphHash) {
      throw new Error("Candidate setup graph identity does not match the worker runtime.");
    }
    const candidate = await openCandidate<Runner>(store, {
      createRunner: ({ schema: runnerSchema, mode, remote }) =>
        createRunner(options.modules, store!, runnerSchema, { ...runnerOptions, mode, remote }),
      localReady: async (candidateRunner) => {
        await candidateRunner.local.ready;
      },
      progress: () => runtimeEvent?.({ at: getTimerTime(), phase: "store-setup", type: "runtime" }),
      remote: options.remote === true,
      runnerSchema: options.storeSchema,
      setup:
        options.setup === undefined
          ? undefined
          : {
              run: async (setupRunner) => {
                await setupRunner.action(
                  options.setup!.reference,
                  {},
                  { allowInternal: true, auth: null },
                );
              },
            },
      targetSchema: options.setupSchema,
    });
    runner = candidate.runner;
    if (slowOpenTimer !== undefined) clearTimeout(slowOpenTimer);
    runtimeEvent?.({ at: getTimerTime(), phase: "ready", type: "runtime" });
    const state = {
      emit: options.emit,
      emitRemote: options.emitRemote,
      opfs,
      pthreads: opened.pthreads,
      runner,
      stops: new Map(),
      store,
      storageBindingId: opened.storageBindingId,
    } as WorkerState;
    state.remote = new WorkerRemote(state);
    holder.state = state;
    return state;
  } catch (error) {
    if (slowOpenTimer !== undefined) clearTimeout(slowOpenTimer);
    runtimeEvent?.(
      runtimeDegradation(storageFault(error) === "corrupt" ? "corrupt" : "failed", {
        error: errorMessage(error),
      }),
    );
    await store?.close().catch(() => undefined);
    opfs.closeAll();
    throw error;
  }
}

export async function openStoreInstance(
  opfs: OpfsDirectory,
  options: {
    debug?: (phase: string, detail?: unknown) => void;
    storagePath: string;
    temporaryStoragePath?: string;
    wasm?: WasmSource;
  },
): Promise<{
  store: WasmStore;
  pthreads: PthreadRegistry;
  storagePath: string;
  storageBindingId: string;
}> {
  const debug = options.debug ?? (() => undefined);
  const pthreads = new PthreadRegistry();
  let storagePath = options.storagePath;
  if (!storagePath.startsWith(":memory:")) {
    debug("worker:opfs:register:start");
    try {
      await registerTursoFiles(opfs, storagePath);
      debug("worker:opfs:register:done");
    } catch (error) {
      if (options.temporaryStoragePath === undefined || storageFault(error) !== "unavailable") {
        throw error;
      }
      storagePath = options.temporaryStoragePath;
      debug("worker:storage:temporary", { error: errorMessage(error) });
    }
  }
  debug("worker:wasm:load:start");
  const wasm = await loadWasmModule(options.wasm, {
    debug: (phase, detail) => debug(phase, detail),
    opfs,
    registry: pthreads,
  });
  const storageBindingId = wasm.bindingContractId();
  debug("worker:wasm:load:done");
  const openAndSetup = async (): Promise<WasmStore> => {
    debug("worker:store:open:start");
    const opened = await WasmStore.openWith(wasm.Store, storagePath, {
      defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      selectorKey: storagePath,
    });
    debug("worker:store:open:done");
    return opened;
  };
  const store = await openAndSetup();
  try {
    debug("worker:store:wal-write:start");
    await store.wal.write();
    debug("worker:store:wal-write:done");
  } catch (error) {
    debug("worker:store:wal-write:error", describeError(error));
  }
  return {
    pthreads,
    storagePath,
    store,
    storageBindingId,
  };
}

const UNAVAILABLE_STORAGE_NAMES = new Set([
  "InvalidStateError",
  "NotAllowedError",
  "NotSupportedError",
  "QuotaExceededError",
  "SecurityError",
  "UnknownError",
]);

/**
 * What a storage open failure says about the store: `unavailable` means this browsing context
 * cannot provide OPFS at all, so a temporary store may stand in; `corrupt` means the file exists
 * but is not a database. Live-owner contention is neither.
 */
export function storageFault(error: unknown): "unavailable" | "corrupt" | undefined {
  const name =
    typeof error === "object" && error !== null ? (error as { name?: unknown }).name : undefined;
  const message = errorMessage(error);
  if (
    (typeof name === "string" && UNAVAILABLE_STORAGE_NAMES.has(name)) ||
    message.includes("requires navigator.storage.getDirectory") ||
    message.includes("storage is unavailable in this browsing context") ||
    message.includes("requires OPFS createSyncAccessHandle support")
  ) {
    return "unavailable";
  }
  if (message.includes("Corrupt database") || message.includes("File is not a database")) {
    return "corrupt";
  }
  return undefined;
}

function post(message: WorkerResponse): void {
  self.postMessage?.(message);
}

function postDebug(
  enabled: boolean | undefined,
  phase: string,
  detail?: unknown,
  postResponse: (message: WorkerResponse) => void = post,
): void {
  if (!enabled) return;
  postResponse({ detail, phase, op: WorkerEvent.Debug });
}

function describeError(error: unknown): unknown {
  if (error instanceof Error)
    return { message: error.message, name: error.name, stack: error.stack };
  return String(error);
}
