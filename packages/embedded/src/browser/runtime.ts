/**

 * Browser worker runtime entrypoint for embedded Convex.
 *
 * @remarks
 * This module is used by the package-owned worker runtime. Applications should
 * construct `ConvexEmbeddedClient` from
 * `@estifanos-sh/convex-embedded/browser` instead.
 *
 * @packageDocumentation
 */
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
import { EMBEDDED_ERROR_CODES, errorMessage } from "../lib/error";
import { randomId } from "../lib/random";
import { createRunner, type Runner } from "../runtime/runner";
import { localGraphHash, localReferenceName } from "../local/internal";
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
import { RotationBreaker } from "../runtime/retirement";
import { loadWasmModule, PthreadRegistry, type WasmSource } from "./artifact";
import { LaneWork, type StoreRecovery } from "./recovery";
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
 * Runtime state owned by an embedded browser worker.
 *
 * @internal
 */
export interface WorkerState {
  /** Runtime event cleanup callback. */
  eventStop?: () => void;
  /** Runtime event sink used by runner and remote lifecycle events. */
  emit?: DiagnosticEventListener;
  /** Exact terminal settlement vectors paired with browser remote diagnostics. */
  emitRemote?: (
    event: EmbeddedRemoteEvent,
    settlements: readonly RemoteMutationSettlement[],
  ) => void;
  /** OPFS bridge used by the Rust/WASM storage imports. */
  opfs: OpfsDirectory;
  /** Local Convex function runner. */
  runner: Runner;
  /** Stops the worker-owned remote replication scheduler. */
  remoteStop?: () => void;
  /** Wakes the worker-owned remote replication scheduler, optionally clearing retry backoff. */
  remoteWake?: (immediate?: boolean) => void;
  /** Resets remote replication so identity negotiation runs before another pull or push. */
  remoteReset?: () => Promise<void>;
  /** Resolves after the configured remote client has started. */
  remoteReady?: Promise<void>;
  /** Clears startup backoff or marks the active startup for an immediate retry. */
  remoteStartWake?: () => void;
  remoteStartImmediate?: boolean;
  /** Consecutive failed remote starts used to bound reconnect backoff. */
  remoteStartAttempt?: number;
  /** Deferred remote startup timer, if remote was configured during init. */
  remoteStartTimer?: ReturnType<typeof setTimeout>;
  /** Canonical remote configuration key owned by this worker runtime. */
  remoteKey?: string;
  /** Live remote transport; retained so a rebuild/offline suspect can close its socket synchronously. */
  remoteTransport?: RemoteTransportHost;
  /** Whether the live transport currently owns an open WebSocket. */
  remoteConnected?: boolean;
  /** Current remote event incarnation and its next ordered sequence. */
  remoteEventGeneration?: number;
  remoteEventSequence?: number;
  /** Last authoritative work snapshot returned by the remote actor. */
  remotePending?: RemotePending;
  /** Latest fenced snapshot replayed to clients that attach after startup. */
  remoteEvent?: EmbeddedRemoteEvent;
  /** Last browser reachability hint; false invalidates readiness and the current socket. */
  remoteNetworkOnline?: boolean;
  /** A network loss invalidated the socket before the remote actor could actively replace it. */
  remoteReconnectRequired?: boolean;
  /** Auth token requests awaiting a main-thread response. */
  remoteAuthPending?: Map<number, RemoteAuthPending>;
  /** Monotonic for the whole worker lifetime so retired auth responses cannot alias a fresh start. */
  remoteAuthRequestId?: number;
  /** True after close begins, so delayed remote startup cannot reopen work. */
  closed?: boolean;
  /** True once the instance is abandoned dead; close must not await its store/remote operations. */
  abandoned?: boolean;
  /** WASM-backed embedded store. */
  store: WasmStore;
  /** Active watch cleanup callbacks keyed by watch ID. */
  stops: Map<number, () => void>;
  /** Loaded storage binding contract for artifact freshness diagnostics. */
  storageBindingId?: string;
  /** emnapi pthread pool for the live store instance; recovery terminates it before a graft. */
  pthreads?: PthreadRegistry;
  /** Store-instance recovery controller; when present, lane ops are watchdog-covered. */
  recovery?: StoreRecovery;
  /** Bounds retired-client rotation churn; a tripped breaker surfaces the terminal retirement signal. */
  rotationBreaker?: RotationBreaker;
  /**
   * Pull-lane watchdog arm held while the resident actor owes pull work.
   *
   * Keyed on the `pending` the actor last reported rather than on a loop's in-flight flag: a
   * resident actor armed for its lifetime would be declared wedged after {@link WATCHDOG_IDLE_MS}
   * of legitimate quiet on a healthy idle connection.
   */
  remotePullWork?: LaneWork;
  /** Permanent authoritative pull failure the resident actor last reported. */
  remotePullDiagnostic?: string;
}

interface RemoteAuthPending {
  reject(error: unknown): void;
  resolve(token: string | null): void;
}

/**
 * A store open/replay slower than this emits a `slow-open` degradation so a UI can show a
 * still-loading notice instead of a dead spinner. Pure observability: it changes no boot timing.
 */
const STORAGE_WAIT_NOTICE_MS = 3_000;
const REMOTE_DEPLOYMENT_MISMATCH_PREFIX = "remote deployment mismatch:";

/** Sink for boot-lifecycle and degradation events surfaced during {@link initRuntime}. */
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

function deploymentMismatchMessage(error: unknown): string | undefined {
  const message = errorMessage(error);
  return message.startsWith(REMOTE_DEPLOYMENT_MISMATCH_PREFIX) ? message : undefined;
}

function emitDeploymentMismatch(state: WorkerState, error: unknown): boolean {
  const message = deploymentMismatchMessage(error);
  if (!message) return false;
  state.emit?.(runtimeDegradation("deployment-mismatch", { error: message }));
  return true;
}

/**
 * Initializes the package-owned worker from an internal init message.
 *
 * @param request - Internal worker initialization request.
 * @param postResponse - Response sink for debug and initialization result messages.
 * @returns Worker state after the generated bundle, WASM artifact, and store are ready.
 * @throws If generated virtual modules, WASM loading, OPFS registration, or store setup fails.
 *
 * @internal
 */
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
    state.remoteReady = ensureWorkerRemoteStarted(
      state,
      request.remote,
      request.debug,
      postResponse,
    );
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
  const separator = setup.reference.lastIndexOf(":");
  const moduleId = separator < 0 ? "" : setup.reference.slice(0, separator);
  const exportName = separator < 0 ? "" : setup.reference.slice(separator + 1);
  const load = localModules[moduleId];
  if (load === undefined || exportName.length === 0) {
    throw new Error(
      `Candidate setup ${setup.reference} is not registered in the loaded local module graph.`,
    );
  }
  const loaded = (await load()) as Record<string, unknown>;
  const value = loaded[exportName];
  if (localReferenceName(value) !== setup.reference || localGraphHash(value) !== setup.graphHash) {
    throw new Error(
      `Candidate setup ${setup.reference} does not match the loaded local module graph.`,
    );
  }
}

async function startWorkerRemote(
  state: WorkerState,
  remote: NonNullable<Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>["remote"]>,
  debug: boolean | undefined,
  postResponse: (message: WorkerResponse) => void,
  eventGeneration: number,
): Promise<void> {
  if (!state.store.remote) {
    throw new Error("Browser remote replication requires a WASM artifact with remote support.");
  }
  rejectPendingRemoteAuth(state, new Error("Browser remote replication restarting."));
  const pendingAuth = new Map<number, RemoteAuthPending>();
  state.remoteAuthPending = pendingAuth;
  const auth: RemoteStartOptions["auth"] | undefined = remote.authFetchToken
    ? ({ forceRefreshToken }) =>
        new Promise<string | null>((resolve, reject) => {
          if (state.remoteAuthPending !== pendingAuth) {
            reject(new Error("Browser remote replication auth request is stale."));
            return;
          }
          const authRequestId = (state.remoteAuthRequestId ?? 0) + 1;
          state.remoteAuthRequestId = authRequestId;
          pendingAuth.set(authRequestId, { reject, resolve });
          postResponse({
            authRequestId,
            forceRefreshToken,
            op: WorkerEvent.AuthTokenRequest,
          });
        })
    : undefined;

  postDebug(debug, "worker:remote:store-start:before", undefined, postResponse);
  const generation = state.recovery?.remoteGeneration ?? 0;
  const stale = () =>
    state.remoteEventGeneration !== eventGeneration ||
    (state.recovery?.remoteGeneration ?? 0) !== generation;
  const ingress = state.store.remoteIngress;
  if (!ingress) {
    throw new Error(
      "Browser remote replication requires a WASM artifact with transport ingress support.",
    );
  }
  const transport = createRemoteTransport(
    remote.operationTimeoutMs ?? 30_000,
    (phase, detail) => postDebug(debug, phase, detail, postResponse),
    ingress,
    () => state.remoteWake?.(),
    (url, blob) => state.runner.handleUpload(url, blob),
    () => state.recovery?.transportActive(generation),
    () => state.recovery?.progress(generation, "push"),
    (connected) => writeWorkerRemoteConnection(state, connected, eventGeneration),
  );
  state.remoteTransport = transport;
  if (!state.store.remoteRun) {
    throw new Error("Browser remote replication requires a WASM artifact that exports remoteRun.");
  }
  state.remotePullWork = new LaneWork(() => state.recovery, "pull");
  state.remotePullDiagnostic = undefined;
  await state.store.remote.start({
    auth,
    clientId: remote.clientId,
    moduleGraphHash: remote.moduleGraphHash,
    operationTimeoutMs: remote.operationTimeoutMs,
    contractId: remote.contractId,
    receiveTimeoutMs: remote.receiveTimeoutMs,
    schemaHash: remote.schemaHash,
    transport,
    notify: (tick) => observeWorkerRemoteTick(state, tick, eventGeneration),
    url: remote.url,
  });
  if (stale()) return;
  // The actor owns the driver until it is closed; its promise settling is the actor exiting.
  void state.store.remoteRun().catch((error: unknown) => {
    if (stale()) return;
    emitWorkerRemoteError(state, error);
  });
  if (!state.store.remote.identity) {
    throw new Error("Browser remote replication requires identity negotiation support.");
  }
  const disarm = state.recovery?.arm("remote-start");
  try {
    await state.store.remote.identity();
    if (stale()) return;
    await state.runner.remote?.scope.write();
  } finally {
    disarm?.();
  }
  if (stale()) return;
  postDebug(debug, "worker:remote:store-start:after", undefined, postResponse);

  postDebug(debug, "worker:remote:loop:start", undefined, postResponse);
  state.remoteStop = startWorkerRemoteLoop(
    state,
    (phase, detail) => postDebug(debug, phase, detail, postResponse),
    () => {
      void rotateRetiredClient(state, remote, debug, postResponse);
    },
    eventGeneration,
  );
}

/**
 * Rotates a retired client incarnation: tears the current remote down, mints a fresh clientId, and
 * restarts the remote so a fresh complete pull re-establishes accepted heads. Unresolved local work
 * survives teardown as dirty rows in the retained store and re-pushes under the new author.
 *
 * @internal
 */
export async function rotateRetiredClient(
  state: WorkerState,
  remote: NonNullable<Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>["remote"]>,
  debug: boolean | undefined,
  postResponse: (message: WorkerResponse) => void,
): Promise<void> {
  const breaker = (state.rotationBreaker ??= new RotationBreaker());
  if (breaker.record(getTimerTime())) {
    postDebug(
      debug,
      "worker:remote:retired:exhausted",
      { clientId: remote.clientId },
      postResponse,
    );
    await stopWorkerRemote(state);
    state.emit?.(
      runtimeDegradation("retired", { error: EMBEDDED_ERROR_CODES.EMBEDDED_CLIENT_RETIRED }),
    );
    return;
  }
  const previous = remote.clientId;
  remote.clientId = randomId("client");
  postDebug(debug, "worker:remote:retired", { next: remote.clientId, previous }, postResponse);
  await stopWorkerRemote(state);
  if (state.closed) return;
  await ensureWorkerRemoteStarted(state, remote, debug, postResponse);
}

interface RemoteEventDetail {
  attempt?: number;
  durationMs?: number;
  error?: unknown;
  foreground?: { actorQueueDepth: number; actorQueueMs: number };
  generation?: number;
  nextRunIn?: number;
  tick?: RemoteTick;
}

function emitWorkerRemoteEvent(
  state: WorkerState,
  status: EmbeddedRemoteEvent["status"],
  detail: RemoteEventDetail = {},
): void {
  const generation = detail.generation ?? state.remoteEventGeneration ?? 0;
  if (generation !== (state.remoteEventGeneration ?? 0)) return;
  // A tick carries a status claim and an accounting record, and the two have different lifetimes.
  // Offline, the claim is wrong and is refused; the counters describe a turn that already ran, so
  // they are reported under the status the client is actually in rather than discarded with it.
  const refused =
    state.remoteNetworkOnline === false &&
    (status === "connected" || status === "tick" || status === "idle");
  if (refused && detail.tick === undefined) return;
  const reported = refused ? "offline" : status;
  const sequence = (state.remoteEventSequence ?? 0) + 1;
  state.remoteEventSequence = sequence;
  const now = getTimerTime();
  const settlements = detail.tick?.settlements ?? [];
  const tick =
    detail.tick === undefined
      ? undefined
      : (() => {
          const { settlements: _settlements, ...diagnosticTick } = detail.tick!;
          return { ...diagnosticTick, retainedRevisions: diagnosticTick.retainedRevisions.length };
        })();
  const event: EmbeddedRemoteEvent = {
    at: now,
    attempt: detail.attempt ?? 0,
    durationMs: detail.durationMs,
    error: detail.error === undefined ? undefined : errorMessage(detail.error),
    foreground: detail.foreground,
    generation,
    nextRunAt: detail.nextRunIn === undefined ? undefined : now + detail.nextRunIn,
    status: reported,
    sequence,
    tick,
    type: "remote",
    storageBindingId: state.storageBindingId,
  };
  state.remoteEvent = event;
  if (state.emitRemote) {
    state.emitRemote(event, settlements);
  } else {
    state.emit?.(event);
  }
}

/** Emits a recovery error through the same generation/sequence fence as transport state. */
export function emitWorkerRemoteError(state: WorkerState, error: unknown): void {
  emitWorkerRemoteEvent(state, "error", { error });
}

export function ensureWorkerRemoteStarted(
  state: WorkerState,
  remote: NonNullable<Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>["remote"]>,
  debug: boolean | undefined,
  postResponse: (message: WorkerResponse) => void,
): Promise<void> {
  if (!state.remoteReset) {
    state.remoteReset = async () => {
      await stopWorkerRemote(state);
      if (state.closed) return;
      await ensureWorkerRemoteStarted(state, remote, debug, postResponse);
    };
  }
  const key = remoteConfigKey(remote);
  if (state.remoteKey !== undefined && state.remoteKey !== key) {
    throw new Error(
      "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
    );
  }
  state.remoteKey = key;
  state.remoteStartWake = () => {
    state.remoteStartAttempt = 0;
    if (state.remoteStartTimer !== undefined) {
      clearTimeout(state.remoteStartTimer);
      state.remoteStartTimer = undefined;
    }
    if (state.remoteReady) {
      state.remoteStartImmediate = true;
      return;
    }
    void ensureWorkerRemoteStarted(state, remote, debug, postResponse);
  };
  if (state.remoteReady) return state.remoteReady;
  let ready: Promise<void> | undefined;
  ready = (async () => {
    if (state.closed) return;
    const eventGeneration = (state.remoteEventGeneration ?? 0) + 1;
    state.remoteEventGeneration = eventGeneration;
    state.remoteEventSequence = 0;
    state.remoteConnected = false;
    state.remoteNetworkOnline ??= true;
    state.remoteReconnectRequired = false;
    state.remotePending = undefined;
    const recoveryGeneration = state.recovery?.remoteGeneration ?? 0;
    const stale = () =>
      state.remoteEventGeneration !== eventGeneration ||
      (state.recovery?.remoteGeneration ?? 0) !== recoveryGeneration;
    postDebug(debug, "worker:remote:start", undefined, postResponse);
    emitWorkerRemoteEvent(state, state.remoteNetworkOnline === false ? "offline" : "starting", {
      generation: eventGeneration,
    });
    try {
      await startWorkerRemote(state, remote, debug, postResponse, eventGeneration);
      if (stale()) return;
      state.remoteStartAttempt = 0;
      emitWorkerRemoteEvent(state, "started", { generation: eventGeneration });
    } catch (error) {
      if (stale()) return;
      postDebug(debug, "worker:remote:error", describeError(error), postResponse);
      if (ready !== undefined && state.remoteReady === ready) state.remoteReady = undefined;
      await state.store.remote?.close().catch(() => undefined);
      if (stale()) return;
      const terminal = emitDeploymentMismatch(state, error);
      const nextRunIn =
        terminal || state.remoteNetworkOnline === false
          ? undefined
          : scheduleWorkerRemoteStart(state, remote, debug, postResponse);
      const status = terminal
        ? "error"
        : state.remoteNetworkOnline === false
          ? "offline"
          : "starting";
      emitWorkerRemoteEvent(state, status, {
        error,
        generation: eventGeneration,
        nextRunIn,
      });
    }
  })();
  ready.catch(() => undefined);
  state.remoteReady = ready;
  return ready;
}

function scheduleWorkerRemoteStart(
  state: WorkerState,
  remote: NonNullable<Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>["remote"]>,
  debug: boolean | undefined,
  postResponse: (message: WorkerResponse) => void,
): number | undefined {
  if (state.closed || state.remoteStartTimer !== undefined) return undefined;
  const attempt = (state.remoteStartAttempt ?? 0) + 1;
  state.remoteStartAttempt = attempt;
  const immediate = state.remoteStartImmediate === true;
  state.remoteStartImmediate = false;
  const delayMs = immediate ? 0 : Math.min(30_000, 500 * 2 ** Math.min(attempt - 1, 6));
  state.remoteStartTimer = setTimeout(() => {
    state.remoteStartTimer = undefined;
    void ensureWorkerRemoteStarted(state, remote, debug, postResponse);
  }, delayMs);
  return delayMs;
}

/**
 * Synchronously tears down the remote replication loop of a suspect instance without touching its
 * store: the loop stop clears timers and unsubscribes only, and the wedged `store.remote.close()`
 * is deliberately never awaited (spec §2 — never await a suspect promise). Remote fields are reset
 * so a later {@link ensureWorkerRemoteStarted} starts a fresh loop.
 *
 * @internal
 */
export function abandonWorkerRemote(state: WorkerState): void {
  if (state.remoteStartTimer !== undefined) {
    clearTimeout(state.remoteStartTimer);
    state.remoteStartTimer = undefined;
  }
  const transport = state.remoteTransport;
  state.remoteTransport = undefined;
  void transport?.close();
  const stop = state.remoteStop;
  state.remoteStop = undefined;
  stop?.();
  state.remoteEventGeneration = (state.remoteEventGeneration ?? 0) + 1;
  state.remoteEventSequence = 0;
  state.remoteConnected = false;
  state.remotePending = undefined;
  state.remoteReconnectRequired = false;
  state.remoteReady = undefined;
  state.remoteReset = undefined;
  state.remoteStartAttempt = 0;
  state.remoteStartImmediate = false;
  state.remoteStartWake = undefined;
  state.remoteKey = undefined;
  state.remoteWake = undefined;
  state.remotePullWork = undefined;
  state.remotePullDiagnostic = undefined;
  rejectPendingRemoteAuth(state, new Error("Browser remote replication rebuilding."));
}

/**
 * Synchronously closes the live remote socket while leaving the replication loop running, so a
 * hung receive settles and the loop reconnects on its own backoff. Used by the recovery
 * controller's offline (transport-suspect) verdict: the store is healthy, only the network is down.
 *
 * @internal
 */
export function closeWorkerRemoteSocket(state: WorkerState): void {
  void state.remoteTransport?.close();
}

/** Invalidates a suspect socket immediately; only a fresh socket callback can confirm reconnection. */
export function writeWorkerRemoteNetwork(state: WorkerState, online: boolean): void {
  const wasOnline = state.remoteNetworkOnline;
  state.remoteNetworkOnline = online;
  if (!online) {
    state.remoteConnected = false;
    state.remoteReconnectRequired = true;
    if (
      wasOnline !== false &&
      state.remoteWake !== undefined &&
      state.remoteTransport !== undefined
    ) {
      closeWorkerRemoteSocket(state);
    }
    emitWorkerRemoteEvent(state, "offline");
    state.remoteWake?.(false);
    return;
  }
  emitWorkerRemoteEvent(state, "starting");
  if (state.remoteWake) state.remoteWake(true);
  else state.remoteStartWake?.();
}

/** Applies one generation-fenced socket state transition from the transport host. @internal */
export function writeWorkerRemoteConnection(
  state: WorkerState,
  connected: boolean,
  generation: number,
): void {
  if (generation !== state.remoteEventGeneration) return;
  if (connected && state.remoteNetworkOnline === false) {
    state.remoteConnected = false;
    if (state.remoteReconnectRequired !== true) {
      state.remoteReconnectRequired = true;
      closeWorkerRemoteSocket(state);
    }
    return;
  }
  if (state.remoteConnected === connected) return;
  state.remoteConnected = connected;
  if (connected) state.remoteReconnectRequired = false;
  emitWorkerRemoteEvent(state, connected ? "connected" : "offline", { generation });
}

export async function stopWorkerRemote(state: WorkerState): Promise<void> {
  if (state.remoteStartTimer !== undefined) {
    clearTimeout(state.remoteStartTimer);
    state.remoteStartTimer = undefined;
  }
  const stop = state.remoteStop;
  state.remoteStop = undefined;
  stop?.();
  state.remoteEventGeneration = (state.remoteEventGeneration ?? 0) + 1;
  state.remoteEventSequence = 0;
  state.remoteConnected = false;
  state.remotePending = undefined;
  state.remoteReconnectRequired = false;
  state.remoteReady = undefined;
  state.remoteStartAttempt = 0;
  state.remoteStartImmediate = false;
  state.remoteStartWake = undefined;
  state.remoteKey = undefined;
  state.remoteWake = undefined;
  state.remoteTransport = undefined;
  state.remotePullWork = undefined;
  state.remotePullDiagnostic = undefined;
  rejectPendingRemoteAuth(state, new Error("Browser remote replication closed."));
  await state.store.remote?.close().catch(() => undefined);
}

/**
 * Transfers a claimed pending upload's bytes during `drain_uploads`. `embedded:upload` mints the
 * upload URL: in a fully local runtime it is an embedded token route handled in-process, while
 * against a live Convex deployment it is a real storage URL that must be POSTed over the network.
 * Routing by URL shape lets in-browser replication complete uploads to either target — the remote
 * branch mirrors the native HttpRemoteUploader (POST bytes, parse `storageId` from the JSON body).
 *
 * @internal
 */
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
  let pendingConnectReject: ((error: Error) => void) | undefined;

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
    if (current) {
      current.onclose = null;
      current.onerror = null;
      current.onmessage = null;
      current.onopen = null;
      // WebSocket.close only accepts 1000 or 3000-4999; a reserved code such as 1009 throws
      // InvalidAccessError, which would escape failInput and leave the socket never woken.
      try {
        current.close(4009, "invalid server message");
      } catch {
        // The socket is already unreachable, which is the state this path wanted.
      }
    }
    closed(reason);
  };

  return {
    armWake: ({ delayMs }) => {
      setTimeout(() => ingress.wake(), delayMs);
    },
    close: async () => {
      debug("worker:remote:transport:close");
      generation += 1;
      const rejectPending = pendingConnectReject;
      pendingConnectReject = undefined;
      const current = socket;
      socket = undefined;
      onConnectionChange(false);
      if (current) {
        current.onclose = null;
        current.onerror = null;
        current.onmessage = null;
        current.onopen = null;
        current.close();
      }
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
        if (previous) {
          previous.onclose = null;
          previous.onerror = null;
          previous.onmessage = null;
          previous.onopen = null;
          previous.close();
        }
        rejectPrevious?.(new Error("websocket connect superseded"));
        const current = new WebSocket(url);
        let settled = false;
        const isCurrent = () => socket === current && generation === socketGeneration;
        const timer = setTimeout(() => {
          if (!isCurrent()) return;
          rejectOnce(new Error(`websocket connect timed out after ${connectTimeoutMs}ms`));
          current.close();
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
          if (!isCurrent()) return;
          onConnectionChange(true);
          onTransportActivity();
          resolveOnce();
        };
        current.onerror = () => {
          if (!isCurrent()) return;
          onConnectionChange(false);
          debug("worker:remote:transport:error");
          if (!settled) {
            rejectOnce(new Error("websocket error"));
            return;
          }
          closed("websocket error");
        };
        current.onclose = (event) => {
          if (!isCurrent()) return;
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
          if (!isCurrent()) return;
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
}

export function handleWorkerRemoteAuthResult(
  state: WorkerState,
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.AuthTokenResult }>,
): void {
  const pending = state.remoteAuthPending?.get(request.authRequestId);
  if (!pending) return;
  state.remoteAuthPending?.delete(request.authRequestId);
  if (request.error) {
    pending.reject(deserializeError(request.error));
  } else {
    pending.resolve(request.token ?? null);
  }
}

/**
 * Applies one resident-actor tick to the worker's own remote state.
 *
 * The actor's observer is the browser's only feed for what a returned tick used to carry: query
 * projection, the authoritative `pending` snapshot, the permanent pull diagnostic, and watchdog
 * liveness. Emitting is deliberately not here — a tick reaches the worker either as an actor
 * observation or as a scheduled turn's result, and those carry different event shapes.
 */
function applyWorkerRemoteTick(state: WorkerState, tick: RemoteTick): void {
  consumeWorkerRemoteTick(state, tick);
  if (tick.pending !== undefined) state.remotePending = tick.pending;
  if (tick.pullSnapshots > 0) state.remotePullDiagnostic = undefined;
  if (tick.pullDiagnostics > 0) {
    state.remotePullDiagnostic = tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR;
  }
  if (remoteTickHasLiveness(tick)) {
    state.recovery?.progress(state.recovery.remoteGeneration, "pull");
  }
  syncWorkerRemotePullArm(state);
  if (workerRemoteIsIdle(state)) state.recovery?.onRemoteIdle();
}

/** Applies and reports one tick the resident actor produced without being asked. @internal */
export function observeWorkerRemoteTick(
  state: WorkerState,
  tick: RemoteTick,
  eventGeneration: number,
): void {
  if (eventGeneration !== (state.remoteEventGeneration ?? 0)) return;
  applyWorkerRemoteTick(state, tick);
  emitWorkerRemoteEvent(state, workerRemoteTickStatus(state), {
    generation: eventGeneration,
    tick,
    ...(state.remotePullDiagnostic === undefined
      ? {}
      : { error: new Error(state.remotePullDiagnostic) }),
  });
}

function workerRemoteIsIdle(state: WorkerState): boolean {
  return (
    state.remoteConnected === true &&
    state.remoteNetworkOnline !== false &&
    remotePendingIsEmpty(state.remotePending)
  );
}

function workerRemoteTickStatus(state: WorkerState): EmbeddedRemoteEvent["status"] {
  if (state.remotePullDiagnostic !== undefined) return "error";
  if (workerRemoteIsIdle(state)) return "idle";
  return state.remoteConnected === true ? "tick" : "starting";
}

/**
 * Holds the pull lane armed for exactly as long as the actor's own `pending` owes pull work.
 *
 * Keyed on observed `pending` rather than on a turn being in flight: a resident actor armed for
 * its lifetime would be declared wedged after a legitimate quiet spell on a healthy idle
 * connection, which is the one thing the owed-gating exists to prevent.
 */
function syncWorkerRemotePullArm(state: WorkerState): void {
  state.remotePullWork?.sync(
    state.remoteNetworkOnline !== false &&
      remotePendingOwesPull(state.remotePending, state.remotePullDiagnostic),
  );
}

/**
 * Runs the browser's replication schedule on the shared loop.
 *
 * What the worker adds to that loop is the six things no other runtime has: network gating, the
 * pull-lane watchdog and its turn bracket, event-generation fencing, the deployment-mismatch stop,
 * retirement rotation, and the worker's own event shape.
 *
 * @internal
 */
export function startWorkerRemoteLoop(
  state: WorkerState,
  debug: (phase: string, detail?: unknown) => void = () => undefined,
  onRetired: () => void = () => undefined,
  eventGeneration: number = state.remoteEventGeneration ?? 0,
): () => void {
  const remote = state.store.remote;
  if (!remote) {
    throw new Error("Browser remote replication requires a WASM artifact with remote support.");
  }
  if (!remote.pull) {
    throw new Error("Browser remote replication requires a WASM artifact that exports remotePull.");
  }
  state.remotePullWork ??= new LaneWork(() => state.recovery, "pull");
  let stopped = false;
  let torndown = false;
  const teardown = (): void => {
    if (torndown) return;
    torndown = true;
    stopped = true;
    localStop?.();
    state.remotePullWork?.sync(false);
    if (state.remoteWake === remoteWake) state.remoteWake = undefined;
  };
  const control = startRemoteLoop(
    remote,
    state.runner,
    async () => undefined,
    (event, tick) => {
      if (event.type !== "remote") return;
      if (tick !== undefined) applyWorkerRemoteTick(state, tick);
      emitWorkerRemoteEvent(state, workerRemoteLoopStatus(state, event), {
        attempt: event.attempt,
        error: event.error === undefined ? undefined : new Error(event.error),
        generation: eventGeneration,
        nextRunIn: event.nextRunAt === undefined ? undefined : event.nextRunAt - getTimerTime(),
        tick,
      });
    },
    async () => {
      teardown();
      onRetired();
    },
    undefined,
    {
      fresh: () => eventGeneration === (state.remoteEventGeneration ?? 0),
      lifecycle: {
        active: () => state.recovery?.onRemoteActive(),
        settled: () => {
          state.recovery?.onRemoteSettled();
          syncWorkerRemotePullArm(state);
        },
      },
      paused: () => stopped || state.remoteNetworkOnline === false,
      terminal: (error) => {
        if (!emitDeploymentMismatch(state, error)) return false;
        teardown();
        return true;
      },
    },
  );
  const remoteWake = (immediate = false): void => {
    if (stopped || state.remoteNetworkOnline === false) return;
    control.wake(immediate);
  };
  state.remoteWake = remoteWake;
  // A local commit means the actor's last `pending` snapshot predates durable work it has not
  // reported yet, so the worker stops calling itself idle until the actor answers.
  const localStop = state.runner.subscribeEvents?.((event) => {
    if (event.type !== "data" || event.source !== "local") return;
    state.remotePending = undefined;
    syncWorkerRemotePullArm(state);
    emitWorkerRemoteEvent(state, state.remoteConnected === true ? "tick" : "starting", {
      generation: eventGeneration,
    });
  });
  if (state.remoteReconnectRequired) {
    state.remoteReconnectRequired = false;
    closeWorkerRemoteSocket(state);
    remoteWake(state.remoteNetworkOnline !== false);
  }
  return () => {
    debug("worker:remote:loop:stop");
    teardown();
    control.stop();
  };
}

/**
 * The worker's own reading of a shared-loop event.
 *
 * A thrown turn the loop will retry is `starting`, not `error`: the browser reports `error` only
 * for a failure replication does not expect to recover from on its own. A tick-carrying error is
 * the permanent authoritative pull diagnostic, which is exactly that.
 */
function workerRemoteLoopStatus(
  state: WorkerState,
  event: EmbeddedRemoteEvent,
): EmbeddedRemoteEvent["status"] {
  if (event.status === "error") {
    return event.tick === undefined && event.nextRunAt !== undefined ? "starting" : "error";
  }
  if (event.status === "started" || event.status === "closed" || event.status === "offline") {
    return event.status;
  }
  if (state.remoteNetworkOnline === false) return "offline";
  if (state.remoteConnected !== true) return "starting";
  return event.status === "connected" ? "tick" : event.status;
}

export function consumeWorkerRemoteTick(state: WorkerState, tick: RemoteTick): void {
  consumeRemoteTick(tick, state.runner, (event) => state.emit?.(event));
}

/**
 * Creates the worker runtime from already-resolved modules and storage schema.
 *
 * @param options - Modules, storage path, setup schema, store schema, and diagnostics.
 * @returns Worker state containing the OPFS bridge, store, runner, and active watches.
 * @throws If OPFS registration, WASM loading, store opening, or schema setup fails.
 *
 * @internal
 */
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
        await candidateRunner.localReady;
      },
      progress: () => runtimeEvent?.({ at: getTimerTime(), phase: "store-setup", type: "runtime" }),
      remote: options.remote === true,
      runnerSchema: options.storeSchema,
      setup:
        options.setup === undefined
          ? undefined
          : {
              run: async (setupRunner) => {
                await setupRunner.runAction(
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
    const state: WorkerState = {
      emit: options.emit,
      emitRemote: options.emitRemote,
      opfs,
      pthreads: opened.pthreads,
      runner,
      stops: new Map(),
      store,
      storageBindingId: opened.storageBindingId,
    };
    holder.state = state;
    return state;
  } catch (error) {
    if (slowOpenTimer !== undefined) clearTimeout(slowOpenTimer);
    runtimeEvent?.(
      runtimeDegradation(isUnreadableStoreError(error) ? "corrupt" : "failed", {
        error: errorMessage(error),
      }),
    );
    await store?.close().catch(() => undefined);
    opfs.closeAll();
    throw error;
  }
}

/**
 * Constructs a fresh physical store instance over the given OPFS bridge: WASM re-instantiation,
 * OPFS re-registration, WAL replay, and a truncating checkpoint. Contract preparation and
 * candidate publication belong to {@link initRuntime}; recovery can therefore replace the
 * physical instance without accidentally running application setup twice. The caller owns the
 * {@link OpfsDirectory} lifecycle.
 *
 * @internal
 */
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
  if (!isTemporaryStoragePath(storagePath)) {
    debug("worker:opfs:register:start");
    try {
      await registerTursoFiles(opfs, storagePath);
      debug("worker:opfs:register:done");
    } catch (error) {
      if (options.temporaryStoragePath === undefined || !isUnavailableOpfsError(error)) throw error;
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

function isTemporaryStoragePath(path: string): boolean {
  return path.startsWith(":memory:");
}

/** Distinguishes unavailable storage from a live-owner conflict that must fail closed. @internal */
export function isUnavailableOpfsError(error: unknown): boolean {
  const name =
    typeof error === "object" && error !== null ? (error as { name?: unknown }).name : undefined;
  if (
    name === "InvalidStateError" ||
    name === "NotAllowedError" ||
    name === "NotSupportedError" ||
    name === "QuotaExceededError" ||
    name === "SecurityError" ||
    name === "UnknownError"
  ) {
    return true;
  }
  const message = errorMessage(error);
  return (
    message.includes("requires navigator.storage.getDirectory") ||
    message.includes("storage is unavailable in this browsing context") ||
    message.includes("requires OPFS createSyncAccessHandle support")
  );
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

/**
 * A store-open failure that means the on-disk bytes are not a readable current-format store: a
 * corrupt header or a file that is not a database at all. These are the turso `LimboError::Corrupt`
 * and `NotADB` messages the Rust storage layer surfaces verbatim across the wasm boundary. A
 * same-format integrity failure discovered after a clean open does not match, so it stays fail-closed.
 */
function isUnreadableStoreError(error: unknown): boolean {
  const message = errorMessage(error);
  return message.includes("Corrupt database") || message.includes("File is not a database");
}

export function rejectPendingRemoteAuth(state: WorkerState, error: unknown): void {
  const pending = state.remoteAuthPending;
  if (!pending) return;
  state.remoteAuthPending = undefined;
  for (const request of pending.values()) request.reject(error);
  pending.clear();
}
