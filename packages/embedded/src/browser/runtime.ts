import type { ConvexModules, EmbeddedReplicationConnectionState } from "../runtime/client";
import { connectionError, failed, type ConnectionFrame } from "../runtime/connection";
import { startRemoteLoop } from "../runtime/replicate";
import { createTrace, type Attributes, type Span, type Trace } from "../runtime/trace";
import { openCandidate } from "../storage/candidate";
import { errorMessage, remoteDeploymentMismatch } from "../lib/error";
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
  RemoteTick,
  RemoteTransportHost,
  RemoteTransportIngress,
  StoreSchema,
} from "../storage/types";
import { getTimerTime, getWallTime } from "../lib/time";
import { number, record, text } from "../lib/record";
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

/** The page side of the worker: where spans, connection frames, and settlements go. */
export interface WorkerPage {
  span(span: Span): void;
  frame(frame: ConnectionFrame): void;
  settled(rejected: boolean): void;
  /** Whether any page currently listens to spans; unforwarded spans cost nothing. */
  listening(): boolean;
}

export interface WorkerState {
  eventStop?: () => void;
  page?: WorkerPage;
  /** The leader term that fences every replication frame this runtime produces. */
  term?: { leader: string; incarnation: string };
  trace: Trace;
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

type RemoteStatus =
  | "starting"
  | "started"
  | "connected"
  | "tick"
  | "idle"
  | "offline"
  | "error"
  | "closed";

const OPEN_EVENT_BY_DEBUG: Record<string, string> = {
  "worker:opfs:register:start": "opfs-register",
  "worker:wasm:load:start": "wasm-load",
  "worker:store:open:start": "store-open",
  "worker:store:setup:start": "store-setup",
  "worker:store:wal-write:start": "store-wal-write",
};

/** The open span's event for a debug phase, or `undefined` when the phase is not a milestone. */
function openEvent(
  phase: string,
  detail: unknown,
): { name: string; attributes?: Attributes } | undefined {
  const named = OPEN_EVENT_BY_DEBUG[phase];
  if (named) return { name: named };
  const fields = record(detail) ?? {};
  if (phase === "worker:opfs:acquire:retry" || phase === "worker:opfs:acquire:reclaimed") {
    return {
      name: "degraded",
      attributes: {
        kind:
          phase === "worker:opfs:acquire:retry" ? "opfs-acquire-retry" : "opfs-acquire-reclaimed",
        attempt: number(fields.attempt),
        waited_ms: number(fields.waitedMs),
      },
    };
  }
  if (phase === "worker:storage:temporary") {
    return {
      name: "degraded",
      attributes: { kind: "temporary-storage", error: text(fields.error) },
    };
  }
  return undefined;
}

const STARTING: ConnectionFrame = { local: { status: "starting" } };

/** The worker's trace: spans go to the page behind `page()` while it listens. */
export function workerTrace(page: () => WorkerPage | undefined): Trace {
  return createTrace("worker", {
    upstream: (span) => {
      const current = page();
      if (current?.listening()) current.span(span);
    },
    listening: () => page()?.listening() === true,
  });
}

export function localCommit(span: Span): boolean {
  return (
    span.name === "store.commit" && span.end !== undefined && span.attributes.source === "local"
  );
}

export async function initFromMessage(
  request: Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>,
  postResponse: (message: WorkerResponse) => void = post,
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
  return await initRuntime({
    debug: request.debug,
    localModules: embedded.localModules,
    modules: embedded.modules,
    manifest: embedded.embeddedManifest,
    moduleGraphHash: request.identity?.moduleGraphHash,
    page: {
      frame: (frame) => postResponse({ frame, op: WorkerEvent.Connection }),
      listening: () => true,
      settled: (rejected) => postResponse({ op: WorkerEvent.Settled, rejected }),
      span: (span) => postResponse({ op: WorkerEvent.Span, span }),
    },
    setupSchema: runtimeStoreSchema,
    setup: request.setup,
    storagePath: request.storagePath,
    temporaryStoragePath: `:memory:${request.storagePath}`,
    storeSchema: runtimeStoreSchema,
    remote: request.remote !== undefined,
  });
}

async function importEmbeddedBundle(): Promise<typeof import("virtual:convex-embedded")> {
  try {
    // Convex refuses to register functions on a page unless this flag is set on its window.
    Reflect.set(globalThis, "__convexAllowFunctionsInBrowser", true);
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
  wakeCount?: number;
  error?: unknown;
  generation?: number;
  nextRunIn?: number;
  tick?: RemoteTick;
}

function tickAttributes(
  tick: RemoteTick,
  detail: RemoteEventDetail,
  status: RemoteStatus,
): Attributes {
  return {
    attempt: detail.attempt ?? 0,
    changed_tables: tick.changedTables,
    dispatch_ms: tick.dispatchMs,
    "hosted.push_ms_max": tick.pushHostedMsMax,
    "hosted.wait_ms": tick.hostedWaitMs,
    page_write_ms: tick.pageWriteMs,
    "pending.inflight": tick.pending?.inflight,
    "pending.mutations": tick.pending?.mutations,
    "pending.scope": tick.pending?.scope,
    "pending.settlements": tick.pending?.settlements,
    "pending.uploads": tick.pending?.uploads,
    plan_ms: tick.planMs,
    "pull.attempted": tick.pullAttempted,
    "pull.changes": tick.pullChangesApplied,
    "pull.diagnostics": tick.pullDiagnostics,
    "pull.snapshots": tick.pullSnapshots,
    "push.accepted": tick.pushAccepted,
    "push.attempted": tick.pushAttempted,
    "push.conflicts": tick.pushConflicts,
    "push.failed": tick.pushFailed,
    "push.rebases": tick.pushRebases,
    pushed: tick.pushed,
    receive_ms: tick.receiveMs,
    received: tick.received,
    reconnected: tick.reconnected,
    rows_applied: tick.rowsApplied,
    sent: tick.sent,
    settle_ms: tick.settleMs,
    status,
    "store.jobs": tick.storeJobs,
    "store.wait_ms": tick.storeWaitMs,
    turn_ms: tick.turnMs,
    wake_count: detail.wakeCount,
  };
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
  /** The last replication frame, replayed to a runner that attaches later. */
  frame?: ConnectionFrame;
  replication: EmbeddedReplicationConnectionState = { status: "starting" };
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

  constructor(private readonly host: Omit<WorkerState, "remote">) {}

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
      const attach = host.trace.open("remote.attach", { attempt: this.startAttempt });
      try {
        await this.start(remote, debug, post, eventGeneration);
        host.trace.close(attach);
        if (stale()) return;
        this.startAttempt = 0;
        this.emit("started", { generation: eventGeneration });
      } catch (error) {
        host.trace.close(attach, error);
        if (stale()) return;
        postDebug(debug, "worker:remote:error", describeError(error), post);
        if (ready !== undefined && this.ready === ready) this.ready = undefined;
        const cancelWake = this.transportWakeCancel;
        cancelWake?.();
        await host.store.remote?.close().catch(() => undefined);
        cancelWake?.();
        if (stale()) return;
        const terminal = remoteDeploymentMismatch(error);
        const nextRunIn =
          terminal || this.networkOnline === false ? undefined : this.schedule(remote, debug, post);
        const status = terminal ? "error" : this.networkOnline === false ? "offline" : "starting";
        this.emit(status, {
          attempt: this.startAttempt,
          error,
          generation: eventGeneration,
          nextRunIn,
        });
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

  emit(status: RemoteStatus, detail: RemoteEventDetail = {}): void {
    const generation = detail.generation ?? this.eventGeneration;
    if (generation !== this.eventGeneration) return;
    const refused =
      this.networkOnline === false &&
      (status === "connected" || status === "tick" || status === "idle" || status === "starting");
    if (refused && detail.tick === undefined) return;
    const reported = refused ? "offline" : status;
    const sequence = ++this.eventSequence;
    const error = detail.error === undefined ? undefined : errorMessage(detail.error);
    const { host } = this;
    this.replication = this.replicationState(reported, error, detail.tick);
    const frame: ConnectionFrame = {
      replication: this.replication,
      ...(host.term === undefined ? {} : { fence: { ...host.term, generation, sequence } }),
    };
    this.frame = frame;
    host.page?.frame(frame);
    const tick = detail.tick;
    if (tick === undefined) {
      if (detail.nextRunIn === undefined) return;
      const retry = host.trace.open("remote.retry", {
        attempt: detail.attempt ?? 0,
        next_run_at: getWallTime() + detail.nextRunIn,
      });
      host.trace.close(retry, detail.error);
      return;
    }
    const live = host.trace.open("remote.tick", tickAttributes(tick, detail, reported));
    for (const reroot of tick.retainedRevisions) {
      live.event("conflict", { id: reroot.id, rev: reroot.revId, table: reroot.table });
    }
    for (const settlement of tick.settlements) {
      live.event("settled", { mutation: settlement.mutationId, outcome: settlement.outcome });
    }
    host.trace.close(live, detail.error);
    if (tick.settlements.length > 0) {
      host.page?.settled(tick.settlements.some((settlement) => settlement.outcome !== "applied"));
    }
  }

  // The one derivation of the replication state the page reports, from the loop's lifecycle facts
  // and the tick's pull outcome; the page only applies frames in order.
  private replicationState(
    status: RemoteStatus,
    error: string | undefined,
    tick: RemoteTick | undefined,
  ): EmbeddedReplicationConnectionState {
    const current = this.replication;
    const pullError =
      this.pullDiagnostic === undefined
        ? undefined
        : connectionError(this.pullDiagnostic, "EMBEDDED_REPLICATION");
    const pending = tick?.pending;
    const online = (): EmbeddedReplicationConnectionState => {
      if (remotePendingIsEmpty(pending)) return { status: "online", sync: "idle" };
      if (pending !== undefined) return { status: "online", sync: "pending" };
      return current.status === "online" ? current : { status: "online", sync: "pending" };
    };
    if (status === "error") {
      return {
        error:
          error?.includes("remote command channel closed") && pullError
            ? pullError
            : connectionError(error ?? "Remote replication failed.", "EMBEDDED_REPLICATION"),
        status: "error",
      };
    }
    if (pullError !== undefined && status !== "closed")
      return { error: pullError, status: "error" };
    switch (status) {
      case "offline":
      case "closed":
      case "starting":
        return { status };
      case "started":
        return current.status === "offline" || current.status === "online"
          ? current
          : { status: "starting" };
      case "tick":
        if (current.status === "offline") return current;
        return pending === undefined ? { status: "online", sync: "pending" } : online();
      default:
        return online();
    }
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
  private status(event?: {
    status: RemoteStatus;
    tick?: object;
    nextRunAt?: number;
  }): RemoteStatus {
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
          if (!remoteDeploymentMismatch(error)) return false;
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
    const localStop = host.trace.subscribe((span) => {
      if (!localCommit(span)) return;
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
    consumeRemoteTick(tick, this.host.runner, () => undefined);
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
  const storageId = text(record(parsed)?.storageId);
  if (storageId === undefined) throw new Error("upload response missing storageId");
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
  localModules?: import("../runtime/runner").LocalModuleMap;
  modules: ConvexModules;
  manifest?: import("../runtime/runner").RuntimeFunctionManifest;
  moduleGraphHash?: string;
  onDebug?: (phase: string, detail?: unknown) => void;
  page?: WorkerPage;
  setupSchema: StoreSchema;
  setup?: { graphHash: string; reference: string };
  remote?: boolean;
  storageWaitNoticeMs?: number;
  storagePath: string;
  temporaryStoragePath?: string;
  storeSchema: StoreSchema;
  wasm?: WasmSource;
}): Promise<WorkerState> {
  const holder: { state?: WorkerState } = {};
  const page = (): WorkerPage | undefined => holder.state?.page ?? options.page;
  const trace = workerTrace(page);
  const opening = trace.open("runtime.open", { runner: "worker", persistence: "durable" });
  let persistence: "durable" | "temporary" = "durable";
  const progress = (event: { name: string; attributes?: Attributes }): void => {
    opening.event(event.name, event.attributes);
    page()?.frame(STARTING);
  };
  const debug = (phase: string, detail?: unknown): void => {
    postDebug(options.debug, phase, detail);
    options.onDebug?.(phase, detail);
    if (phase === "worker:wasm:thread:error" || phase === "worker:wasm:thread:messageerror") {
      const message = text(record(detail)?.message) ?? "embedded storage worker thread crashed";
      page()?.frame(failed(message));
      return;
    }
    const event = openEvent(phase, detail);
    if (event === undefined) return;
    if (phase === "worker:storage:temporary") {
      persistence = "temporary";
      opening.set({ persistence });
    }
    progress(event);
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
  const slowOpenTimer = setTimeout(() => {
    progress({
      name: "degraded",
      attributes: { kind: "slow-open", waited_ms: getTimerTime() - openStartedAt },
    });
  }, options.storageWaitNoticeMs ?? STORAGE_WAIT_NOTICE_MS);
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
      localModules: options.localModules,
      moduleGraphHash: options.moduleGraphHash,
      manifest: options.manifest,
      remote: options.remote,
      trace,
    };
    let runner: Runner;
    progress({ name: "store-setup" });
    const setup = options.setup;
    if (setup !== undefined && setup.graphHash !== options.moduleGraphHash) {
      throw new Error("Candidate setup graph identity does not match the worker runtime.");
    }
    const candidate = await openCandidate<Runner>(store, {
      createRunner: ({ schema: runnerSchema, mode, remote }) =>
        createRunner(options.modules, opened.store, runnerSchema, {
          ...runnerOptions,
          mode,
          remote,
        }),
      localReady: async (candidateRunner) => {
        await candidateRunner.local.ready;
      },
      progress: () => progress({ name: "store-setup" }),
      remote: options.remote === true,
      runnerSchema: options.storeSchema,
      setup: setup && {
        run: async (setupRunner) => {
          await setupRunner.action(setup.reference, {}, { allowInternal: true, auth: null });
        },
      },
      targetSchema: options.setupSchema,
    });
    runner = candidate.runner;
    clearTimeout(slowOpenTimer);
    opening.event("ready");
    trace.close(opening);
    page()?.frame({ local: { persistence, status: "ready" } });
    const host: Omit<WorkerState, "remote"> = {
      opfs,
      page: options.page,
      pthreads: opened.pthreads,
      runner,
      stops: new Map(),
      store,
      storageBindingId: opened.storageBindingId,
      trace,
    };
    const state: WorkerState = Object.assign(host, { remote: new WorkerRemote(host) });
    holder.state = state;
    return state;
  } catch (error) {
    clearTimeout(slowOpenTimer);
    opening.event("degraded", {
      kind: storageFault(error) === "corrupt" ? "corrupt" : "failed",
      error: errorMessage(error),
    });
    trace.close(opening, error);
    page()?.frame(failed(error));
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
  const name = text(record(error)?.name);
  const message = errorMessage(error);
  if (
    (name !== undefined && UNAVAILABLE_STORAGE_NAMES.has(name)) ||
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
