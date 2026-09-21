import type { EmbeddedReplicationConnectionState } from "../runtime/client";
import { connectionError, type ConnectionFrame } from "../runtime/connection";
import { describe, Replication } from "../runtime/replicate";
import { Trace } from "../runtime/trace";
import { errorMessage, remoteDeploymentMismatch } from "../lib/error";
import {
  consumeRemoteTick,
  remotePendingIsEmpty,
  remotePendingOwesPull,
  REMOTE_PULL_DIAGNOSTIC_ERROR,
  remoteTickHasLiveness,
} from "../runtime/rev";
import type { RemoteStartOptions, RemotePending, RemoteTick } from "../storage/types";
import { getWallTime } from "../lib/time";
import { LaneWork, remoteTickChangesStore } from "./recovery";
import {
  deserializeError,
  type RemoteInit,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";
import { Transport } from "./transport";
import { Upload } from "./upload";
import type { Worker } from "./runtime";

/**
 * One value for the socket lifecycle, so a teardown assigns a whole state instead of clearing a
 * subset of flags. `networkOnline` stays outside it because a device property outlives any one
 * connection, and `refusedSocket` names a socket left standing by the transport that holds it.
 */
export type RemoteSocketState =
  | { kind: "idle" }
  | { kind: "open" }
  | { kind: "invalidated"; refusedSocket: boolean };

type Post = (message: WorkerResponse) => void;

/** The page runtime that attached the remote: its configuration, and where auth requests go. */
interface RemoteAttach {
  init: RemoteInit;
  post: Post;
}

interface RemoteAuthPending {
  reject(error: unknown): void;
  resolve(token: string | null): void;
}

type RemoteStatus =
  | "starting"
  | "started"
  | "connected"
  | "tick"
  | "idle"
  | "offline"
  | "error"
  | "closed";

interface RemoteEventDetail {
  attempt?: number;
  wakeCount?: number;
  error?: unknown;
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
  tick?: (tick: RemoteTick) => void;
  ready?: Promise<void>;
  transport?: Transport;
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
  private attached?: RemoteAttach;
  private key?: string;
  /** The transport the actor still holds after a close; a wake it arms later is cancelled here. */
  private last?: Transport;
  private startWake?: () => void;
  private startImmediate = false;
  private startAttempt = 0;
  private startTimer?: ReturnType<typeof setTimeout>;
  private authPending?: Map<number, RemoteAuthPending>;
  private authRequestId = 0;

  constructor(private readonly host: Worker) {}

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

  /** Adopts `init` as the configuration; `false` when a different one is already adopted. */
  adopt(init: RemoteInit): boolean {
    const key = JSON.stringify({
      authFetchToken: init.authFetchToken,
      moduleGraphHash: init.moduleGraphHash,
      operationTimeoutMs: init.operationTimeoutMs ?? null,
      contractId: init.contractId,
      receiveTimeoutMs: init.receiveTimeoutMs ?? null,
      schemaHash: init.schemaHash,
      url: init.url,
    });
    if (this.key !== undefined && this.key !== key) return false;
    this.key = key;
    return true;
  }

  ensure(init: RemoteInit, post: Post): Promise<void> {
    const host = this.host;
    if (!this.adopt(init)) {
      throw new Error(
        "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
      );
    }
    const attach: RemoteAttach = { init, post };
    this.attached = attach;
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
      void this.ensure(init, post);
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
      host.debug.write("worker:remote:start");
      this.emit(this.networkOnline === false ? "offline" : "starting", {
        generation: eventGeneration,
      });
      const span = host.trace.open("remote.attach", { attempt: this.startAttempt });
      try {
        await this.start(attach, eventGeneration);
        host.trace.close(span);
        if (stale()) return;
        this.startAttempt = 0;
        this.emit("started", { generation: eventGeneration });
      } catch (error) {
        host.trace.close(span, error);
        if (stale()) return;
        host.debug.error("worker:remote:error", error);
        if (ready !== undefined && this.ready === ready) this.ready = undefined;
        this.last?.disarm();
        await host.store.remote?.close().catch(() => undefined);
        this.last?.disarm();
        if (stale()) return;
        const terminal = remoteDeploymentMismatch(error);
        const nextRunIn =
          terminal || this.networkOnline === false ? undefined : this.schedule(attach);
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

  /** Tears the replication down and starts it again for the runtime that attached it. */
  async reset(): Promise<void> {
    await this.close();
    const attached = this.attached;
    if (this.host.closed || attached === undefined) return;
    await this.ensure(attached.init, attached.post);
  }

  private async start(attach: RemoteAttach, eventGeneration: number): Promise<void> {
    const host = this.host;
    const { init, post } = attach;
    if (!host.store.remote) {
      throw new Error("Browser remote replication requires a WASM artifact with remote support.");
    }
    this.rejectAuth(new Error("Browser remote replication restarting."));
    const pendingAuth = new Map<number, RemoteAuthPending>();
    this.authPending = pendingAuth;
    const auth: RemoteStartOptions["auth"] | undefined = init.authFetchToken
      ? ({ forceRefreshToken }) =>
          new Promise<string | null>((resolve, reject) => {
            if (this.authPending !== pendingAuth) {
              reject(new Error("Browser remote replication auth request is stale."));
              return;
            }
            const authRequestId = ++this.authRequestId;
            pendingAuth.set(authRequestId, { reject, resolve });
            post({ authRequestId, forceRefreshToken, op: "auth" });
          })
      : undefined;

    host.debug.write("worker:remote:store-start:before");
    const generation = host.recovery?.remoteGeneration ?? 0;
    const stale = () =>
      this.eventGeneration !== eventGeneration ||
      (host.recovery?.remoteGeneration ?? 0) !== generation;
    const ingress = host.store.binding.remoteIngress;
    if (!ingress) {
      throw new Error(
        "Browser remote replication requires a WASM artifact with transport ingress support.",
      );
    }
    const transport = new Transport(ingress, new Upload(host.runner), {
      active: () => host.recovery?.transportActive(generation),
      connectTimeoutMs: init.operationTimeoutMs ?? 30_000,
      connected: (connected) => this.connection.write(connected, eventGeneration),
      debug: host.debug,
      progress: () => host.recovery?.progress(generation, "push"),
      wake: () => this.wake?.(),
    });
    this.transport = transport;
    this.last = transport;
    const { remoteRun } = host.store.binding;
    if (!remoteRun) {
      throw new Error(
        "Browser remote replication requires a WASM artifact that exports remoteRun.",
      );
    }
    this.pullWork = new LaneWork(() => host.recovery, "pull");
    this.pullDiagnostic = undefined;
    await host.store.remote.start({
      auth,
      convexClientHeader: init.convexClientHeader,
      moduleGraphHash: init.moduleGraphHash,
      operationTimeoutMs: init.operationTimeoutMs,
      contractId: init.contractId,
      receiveTimeoutMs: init.receiveTimeoutMs,
      schemaHash: init.schemaHash,
      transport,
      notify: (tick) => this.observe(tick, eventGeneration),
      storeChanged: () => {
        this.storeChanged = true;
        host.recovery?.onStoreChange();
      },
      url: init.url,
    });
    if (stale()) return;
    // The resident actor runs for the store's lifetime; if it returns, the driver is gone and
    // every command on its channel fails from here on. A fresh actor is started in its place,
    // backing off like a start that failed.
    void remoteRun().then(
      () => {
        if (stale()) return;
        void this.restart(attach, new Error("Browser remote replication actor exited."));
      },
      (error: unknown) => {
        if (stale()) return;
        void this.restart(attach, error);
      },
    );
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
    host.debug.write("worker:remote:store-start:after");

    host.debug.write("worker:remote:loop:start");
    this.stop = this.loop(eventGeneration);
  }

  private async restart(attach: RemoteAttach, error: unknown): Promise<void> {
    this.host.debug.error("worker:remote:exit", error);
    this.error(error);
    const attempt = this.startAttempt;
    await this.close();
    if (this.host.closed) return;
    this.startAttempt = attempt;
    if (remoteDeploymentMismatch(error)) {
      this.emit("error", { error });
      return;
    }
    const nextRunIn = this.schedule(attach);
    this.emit(this.networkOnline === false ? "offline" : "starting", { error, nextRunIn });
  }

  private schedule(attach: RemoteAttach): number | undefined {
    if (this.host.closed || this.startTimer !== undefined) return undefined;
    const attempt = ++this.startAttempt;
    const immediate = this.startImmediate;
    this.startImmediate = false;
    const delayMs = immediate ? 0 : Math.min(30_000, 500 * 2 ** Math.min(attempt - 1, 6));
    this.startTimer = setTimeout(() => {
      this.startTimer = undefined;
      void this.ensure(attach.init, attach.post);
    }, delayMs);
    return delayMs;
  }

  /** Tears the replication down; `closeRemote: false` leaves the store's remote for the caller. */
  async close(closeRemote = true): Promise<void> {
    if (this.startTimer !== undefined) {
      clearTimeout(this.startTimer);
      this.startTimer = undefined;
    }
    const transport = this.transport ?? this.last;
    this.last = transport;
    const stop = this.stop;
    this.stop = undefined;
    stop?.();
    transport?.disarm();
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
    transport?.disarm();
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
    result: (request: Extract<WorkerRequest, { op: "auth" }>): void => {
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
    host.page.frame(frame);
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
    if (tick.settlements.length > 0) {
      host.page.settled(tick.settlements.some((settlement) => settlement.outcome !== "applied"));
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
      if (pending !== undefined) return { status: "online", sync: "queued" };
      return current.status === "online" ? current : { status: "online", sync: "queued" };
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
        return pending === undefined ? { status: "online", sync: "queued" } : online();
      default:
        return online();
    }
  }

  error(error: unknown): void {
    this.emit("error", { error });
  }

  // Bookkeeping after the loop consumed `tick`; the loop's span already describes it.
  private apply(tick: RemoteTick): void {
    const host = this.host;
    if (!this.storeChanged && remoteTickChangesStore(tick)) host.recovery?.onStoreChange();
    if (tick.pending !== undefined) this.pending = tick.pending;
    // A refusal is reported on the tick it happens; afterwards the driver holds it and the
    // connection reads as it is, since everything else keeps replicating.
    this.pullDiagnostic =
      tick.pullDiagnostics > 0 ? (tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR) : undefined;
    if (remoteTickHasLiveness(tick)) {
      host.recovery?.progress(host.recovery.remoteGeneration, "pull");
    }
    this.arm();
  }

  // A tick the actor delivered outside a pull: the running loop consumes and spans it as its own.
  observe(tick: RemoteTick, eventGeneration: number): void {
    if (eventGeneration !== this.eventGeneration) return;
    if (this.tick !== undefined) {
      this.tick(tick);
      return;
    }
    describe(this.host.trace, tick, () => this.consume(tick));
    this.apply(tick);
    this.emit(this.status(), {
      generation: eventGeneration,
      tick,
      ...(this.pullDiagnostic === undefined ? {} : { error: new Error(this.pullDiagnostic) }),
    });
  }

  // The loop's frame contributes only the lifecycle facts state cannot hold — that it went
  // offline, failed, or closed — never a competing answer to "is there work left".
  private status(loop?: {
    replication: EmbeddedReplicationConnectionState;
    tick?: RemoteTick;
  }): RemoteStatus {
    const status = loop?.replication.status;
    if (status === "error" || status === "closed" || status === "offline") return status;
    if (this.pullDiagnostic !== undefined) return "error";
    if (this.networkOnline === false) return "offline";
    if (!this.open) return "starting";
    return remotePendingIsEmpty(this.pending) ? "idle" : "tick";
  }

  private arm(): void {
    this.pullWork?.sync(this.networkOnline !== false && remotePendingOwesPull(this.pending));
  }

  loop(eventGeneration: number = this.eventGeneration): () => void {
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
      this.tick = undefined;
    };
    const control = new Replication(
      remote,
      host.runner,
      async () => undefined,
      (frame, tick) => {
        if (tick !== undefined) this.apply(tick);
        const replication = frame.replication;
        this.emit(this.status(replication === undefined ? undefined : { replication, tick }), {
          error: replication?.status === "error" ? new Error(replication.error.message) : undefined,
          generation: eventGeneration,
          tick,
        });
      },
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
    this.tick = (tick) => control.tick(tick);
    const localStop = host.trace.subscribe((span) => {
      if (Trace.commit(span)?.source !== "local") return;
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
      host.debug.write("worker:remote:loop:stop");
      teardown();
      control.stop();
    };
  }

  consume(tick: RemoteTick): void {
    consumeRemoteTick(tick, this.host.runner);
  }
}
