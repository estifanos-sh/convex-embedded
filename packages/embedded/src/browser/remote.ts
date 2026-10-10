import type { Standing } from "../runtime/runner";
import type { EmbeddedReplicationConnectionState } from "../runtime/connection";
import { Backoff } from "../lib/backoff";
import { connectionError } from "../runtime/connection";
import { describe, Replication } from "../runtime/replicate";
import { Trace } from "../runtime/trace";
import { EmbeddedError, remoteClosed, remoteDeploymentMismatch, storeReopen } from "../lib/error";
import { record, text } from "../lib/record";
import {
  consumeRemoteTick,
  remotePendingIsEmpty,
  remotePendingOwesPull,
  REMOTE_PULL_DIAGNOSTIC_ERROR,
  remoteTickChangesStore,
  remoteTickHasLiveness,
} from "../runtime/rev";
import type {
  RemoteStartOptions,
  RemotePending,
  RemoteTick,
  RemoteTransportHost,
  RemoteTransportIngress,
} from "../storage/types";
import { getTimerTime, getWallTime } from "../lib/time";
import { UploadToken } from "../runtime/upload-token";
import {
  deserializeError,
  type RemoteInit,
  type WorkerFrame,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";
import type { Worker } from "./runtime";

/** The actor reading this socket's frames has ended, so nothing reads them any more. */
const ACTOR_ENDED = "the replication actor ended";
const START_DELAY_MS = 500;
const START_BACKOFF = new Backoff(START_DELAY_MS, 30_000);

/**
 * The one socket lifecycle. `idle` holds no socket; `connect` holds one that has not opened and
 * the rejection of the connect awaiting it; `open` holds a live one. `invalidated` is an offline
 * hint that has not cleared, still holding whatever socket it found; one that opens inside the
 * window is `refused` and closed once the hint clears. Every socket event checks that its socket
 * is still the one held, so a superseded or discarded socket cannot speak for the remote.
 * `networkOnline` stays outside because a device property outlives any one connection.
 */
export type RemoteSocketState =
  | { kind: "idle" }
  | { kind: "connect"; socket: WebSocket; reject: (error: Error) => void }
  | { kind: "open"; socket: WebSocket }
  | { kind: "invalidated"; socket?: WebSocket; refused: boolean };

const RANKS: Readonly<Record<Standing, number>> = { standby: 0, held: 1, fresh: 2 };

type Post = (message: WorkerResponse) => void;

interface RemoteAuthPending {
  reject(error: unknown): void;
  resolve(token: string | null, provider: number | undefined): void;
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
  error?: unknown;
  generation?: number;
  nextRunIn?: number;
  tick?: RemoteTick;
}

/**
 * The worker's side of hosted replication: one socket, one start/backoff schedule, one pull
 * loop, one event generation, and the one derivation of the replication status it reports. The
 * actor reaches the socket through `transport`; every tick, whether the actor observed it or the
 * loop pulled it, lands here first and is described from this state alone.
 */
export class WorkerRemote {
  ready?: Promise<void>;
  socket: RemoteSocketState = { kind: "idle" };
  ingress?: RemoteTransportIngress;
  control?: Replication;
  eventGeneration = 0;
  eventSequence = 0;
  pending?: RemotePending;
  /** The last replication frame, replayed to a runner that attaches later. */
  frame?: WorkerFrame;
  replication: EmbeddedReplicationConnectionState = { status: "starting" };
  networkOnline?: boolean;
  pullDiagnostic?: string;
  storeChanged?: boolean;
  private attached?: { init: RemoteInit; post: Post };
  /**
   * The standing of the claim that made `attached.post` the session's page: none while it is
   * only the first page to attach, which may start the session only while the store stands
   * signed out, so a leader that took over never authenticates the shared store as its own
   * page's identity before the page whose claim held it re-asserts it.
   */
  private standing: Standing | undefined;
  /** Whether a start waits for a claim, because the store holds an identity and none claimed. */
  private held = false;
  private closing?: Promise<void>;
  private key?: string;
  private connectTimeoutMs = 30_000;
  private localStop?: () => void;
  private partitionStop?: () => void;
  private pullDisarm?: () => void;
  /** Whether the loop's last turn failed and it now waits out the backoff before the next. */
  private backoff = false;
  private wakeTimer?: ReturnType<typeof setTimeout>;
  /**
   * Aborts the uploads and downloads in flight when the socket goes: a transfer ends by its answer
   * or that event, never by how long it takes, so a large file on a slow link still lands.
   */
  private transfers = new AbortController();
  private startImmediate = false;
  private startAttempt = 0;
  private startTimer?: ReturnType<typeof setTimeout>;
  private authPending?: Map<number, RemoteAuthPending>;
  private authRequestId = 0;

  constructor(private readonly host: Worker) {}

  /** Whether a start is scheduled, running, or looping. */
  get active(): boolean {
    return (
      this.key !== undefined ||
      this.ready !== undefined ||
      this.startTimer !== undefined ||
      this.control !== undefined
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
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
      );
    }
    // The page the session takes its tokens from stays its owner until another claims it.
    this.attached = { init, post: this.attached?.post ?? post };
    if (this.ready) return this.ready;
    let ready: Promise<void> | undefined;
    ready = (async () => {
      if (this.closing) await this.closing;
      if (host.closed || this.attached === undefined || (ready && this.ready !== ready)) return;
      this.held =
        this.standing === undefined &&
        ((await host.runner.identity.read())?.identity ?? null) !== null;
      if (this.held) return;
      const attached = this.attached;
      const eventGeneration = this.eventGeneration + 1;
      this.eventGeneration = eventGeneration;
      this.eventSequence = 0;
      this.socket = { kind: "idle" };
      this.networkOnline ??= true;
      this.pending = undefined;
      this.emit(this.networkOnline === false ? "offline" : "starting", {
        generation: eventGeneration,
      });
      const span = host.trace.open("remote.attach", { attempt: this.startAttempt });
      try {
        await this.start(attached.init, attached.post, eventGeneration);
        host.trace.close(span);
        if (this.stale(eventGeneration)) return;
        this.startAttempt = 0;
        this.emit("started", { generation: eventGeneration });
      } catch (error) {
        host.trace.close(span, error);
        if (this.stale(eventGeneration)) return;
        this.disarm();
        await this.closeResident();
        this.disarm();
        if (this.stale(eventGeneration)) return;
        if (ready !== undefined && this.ready === ready) this.ready = undefined;
        const terminal = remoteDeploymentMismatch(error) || storeReopen(error);
        const nextRunIn = terminal || this.networkOnline === false ? undefined : this.schedule();
        const status = terminal
          ? "error"
          : this.networkOnline === false
            ? "offline"
            : this.retryStatus(nextRunIn);
        this.emit(status, {
          attempt: this.startAttempt,
          error,
          generation: eventGeneration,
          nextRunIn,
        });
        if (storeReopen(error)) host.reopen?.(error);
      }
    })();
    ready.catch(() => undefined);
    this.ready = ready;
    return ready;
  }

  /** Whether the session takes its tokens from `post`'s page. */
  owns(post: Post): boolean {
    return this.attached?.post === post;
  }

  /**
   * Makes `post`'s page the one the session takes its tokens from, unless a claim of a higher
   * standing holds it; answers whether it does. A session authenticates as one identity, so one
   * bound to another page's provider is started again under this page's.
   */
  async own(post: Post, standing: Standing): Promise<boolean> {
    const attached = this.attached;
    if (attached === undefined) return false;
    // The holder re-claiming keeps the session at the higher of its standings.
    if (attached.post === post && this.standing !== undefined) {
      if (RANKS[standing] > RANKS[this.standing]) this.standing = standing;
      if (!this.held) return true;
    } else if (this.standing !== undefined && RANKS[standing] < RANKS[this.standing]) {
      return false;
    } else {
      this.standing = standing;
    }
    if (attached.post === post && !this.held) return true;
    this.attached = { init: attached.init, post };
    await this.reset();
    return true;
  }

  /**
   * The holder `from` left: its standing goes with it, and in the same step `to` (when there is
   * one) takes the session as a standby, so no claim of a page that is gone outranks the
   * successor or the claims after it. Answers whether `from` still held the session.
   */
  handOff(from: Post, to: Post | undefined): boolean {
    const attached = this.attached;
    if (attached === undefined || attached.post !== from) return false;
    this.standing = to === undefined ? undefined : "standby";
    if (to === undefined) return true;
    this.attached = { init: attached.init, post: to };
    void this.reset().catch(() => undefined);
    return true;
  }

  /** Tears the replication down and starts it again for the runtime that attached it. */
  async reset(): Promise<void> {
    const attached = this.attached;
    const closing = this.close();
    // The configuration outlives the incarnation: a follower attaching while the old one
    // closes is judged against it, not admitted into an unconfigured gap.
    if (attached !== undefined) this.adopt(attached.init);
    await closing;
    if (this.host.closed || attached === undefined) return;
    await this.ensure(attached.init, attached.post);
  }

  private stale(eventGeneration: number): boolean {
    return this.eventGeneration !== eventGeneration || this.host.state !== "open";
  }

  private async start(init: RemoteInit, post: Post, eventGeneration: number): Promise<void> {
    const host = this.host;
    const { remote } = host.store;
    const { remoteIngress: ingress, remoteRun } = host.store.binding;
    if (!remote || !ingress || !remoteRun) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "Browser remote replication requires a WASM artifact with remote support.",
      );
    }
    this.rejectAuth(
      new EmbeddedError("EMBEDDED_REPLICATION", "Browser remote replication restarting."),
    );
    const pendingAuth = new Map<number, RemoteAuthPending>();
    this.authPending = pendingAuth;
    // The page's token provider this session's first token came from. Every later token must come
    // from the same one: a session authenticates as one identity, and an auth change starts a new
    // session instead.
    let bound: number | undefined;
    const auth: RemoteStartOptions["auth"] | undefined = init.authFetchToken
      ? ({ forceRefreshToken }) =>
          new Promise<string | null>((resolve, reject) => {
            if (this.authPending !== pendingAuth) {
              reject(
                new EmbeddedError(
                  "EMBEDDED_REPLICATION",
                  "Browser remote replication auth request is stale.",
                ),
              );
              return;
            }
            const authRequestId = ++this.authRequestId;
            pendingAuth.set(authRequestId, {
              reject,
              resolve: (token, provider) => {
                if (bound !== undefined && provider !== bound) {
                  reject(
                    new EmbeddedError(
                      "EMBEDDED_REPLICATION",
                      "Browser remote replication auth answered another token provider.",
                    ),
                  );
                  return;
                }
                bound = provider;
                resolve(token);
              },
            });
            post({
              authRequestId,
              forceRefreshToken,
              op: "auth",
              ...(bound === undefined ? {} : { provider: bound }),
            });
          })
      : undefined;
    this.ingress = ingress;
    this.connectTimeoutMs = init.operationTimeoutMs ?? 30_000;
    this.pullDiagnostic = undefined;
    await remote.start({
      auth,
      convexClientHeader: init.convexClientHeader,
      moduleGraphHash: init.moduleGraphHash,
      operationTimeoutMs: init.operationTimeoutMs,
      contractId: init.contractId,
      receiveTimeoutMs: init.receiveTimeoutMs,
      schemaHash: init.schemaHash,
      transport: this.transport,
      notify: (tick) => this.observe(tick, eventGeneration),
      storeChanged: () => {
        this.storeChanged = true;
        host.recovery?.changed();
      },
      url: init.url,
    });
    if (this.stale(eventGeneration)) return;
    // The resident actor runs for the store's lifetime; if it returns, the driver is gone and
    // every command on its channel fails from here on. A fresh actor is started in its place,
    // backing off like a start that failed.
    void remoteRun().then(
      () => {
        if (this.stale(eventGeneration)) return;
        void this.restart(
          new EmbeddedError("EMBEDDED_REPLICATION", "Browser remote replication actor exited."),
        );
      },
      (error: unknown) => {
        if (this.stale(eventGeneration)) return;
        void this.restart(error);
      },
    );
    const disarm = host.recovery?.arm("remote-start");
    try {
      // Through the runner, so a session that moves the store to its identity's partition reruns
      // every watch there.
      await (host.runner.remote?.identity.read() ?? remote.identity());
      if (this.stale(eventGeneration)) return;
      await host.runner.remote?.scope.write();
    } finally {
      disarm?.();
    }
    if (this.stale(eventGeneration)) return;
    this.loop(eventGeneration);
  }

  private async restart(error: unknown): Promise<void> {
    this.error(error);
    const attempt = this.startAttempt;
    const attached = this.attached;
    const closing = this.close();
    if (attached !== undefined) {
      this.adopt(attached.init);
      this.attached = attached;
    }
    await closing;
    if (this.host.closed) return;
    if (this.ready) return;
    this.startAttempt = attempt;
    if (remoteDeploymentMismatch(error) || storeReopen(error)) {
      this.emit("error", { error });
      if (storeReopen(error)) this.host.reopen?.(error);
      return;
    }
    const nextRunIn = this.schedule();
    this.emit(this.networkOnline === false ? "offline" : this.retryStatus(nextRunIn), {
      error,
      nextRunIn,
    });
  }

  private closeResident(): Promise<void> {
    if (this.closing) return this.closing;
    const closed = this.host.store.remote?.close().catch(() => undefined) ?? Promise.resolve();
    const closing = closed.finally(() => {
      if (this.closing === closing) this.closing = undefined;
    });
    this.closing = closing;
    return closing;
  }

  // A failed turn that retries after the base delay reads as a restart. One that keeps failing
  // has doubled its delay; then the failure is the state, and its message is what a page shows.
  private retryStatus(nextRunIn: number | undefined): RemoteStatus {
    return nextRunIn !== undefined && nextRunIn >= 2 * START_DELAY_MS ? "error" : "starting";
  }

  private schedule(): number | undefined {
    const attached = this.attached;
    if (this.host.closed || this.startTimer !== undefined || attached === undefined) {
      return undefined;
    }
    const attempt = ++this.startAttempt;
    const immediate = this.startImmediate;
    this.startImmediate = false;
    const delayMs = immediate ? 0 : START_BACKOFF.wait(attempt - 1);
    this.startTimer = setTimeout(() => {
      this.startTimer = undefined;
      void this.ensure(attached.init, attached.post);
    }, delayMs);
    return delayMs;
  }

  /** Tears the replication down; `closeRemote: false` leaves the store's remote for the caller. */
  async close(closeRemote = true): Promise<void> {
    if (this.startTimer !== undefined) {
      clearTimeout(this.startTimer);
      this.startTimer = undefined;
    }
    this.stop();
    this.disarm();
    this.eventGeneration += 1;
    this.eventSequence = 0;
    const previous = this.socket;
    this.socket = { kind: "idle" };
    if (previous.kind !== "idle" && previous.socket !== undefined) {
      if (previous.kind === "connect")
        previous.reject(
          new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"),
        );
      this.discard(previous.socket);
    }
    this.pending = undefined;
    this.ready = undefined;
    this.attached = undefined;
    this.startAttempt = 0;
    this.startImmediate = false;
    this.key = undefined;
    this.pullDiagnostic = undefined;
    this.storeChanged = undefined;
    this.rejectAuth(
      new EmbeddedError("EMBEDDED_REPLICATION", "Browser remote replication closed."),
    );
    if (closeRemote) await this.closeResident();
    this.disarm();
  }

  readonly network = {
    write: (online: boolean): void => {
      const wasOnline = this.networkOnline;
      this.networkOnline = online;
      if (!online) {
        const previous = this.socket;
        if (previous.kind === "idle") this.socket = { kind: "invalidated", refused: false };
        else if (previous.kind !== "connect") {
          const refused = previous.kind === "invalidated" && previous.refused;
          this.socket = { kind: "invalidated", socket: previous.socket, refused };
        }
        if (wasOnline !== false && this.control !== undefined) void this.transport.close();
        this.emit("offline");
        return;
      }
      if (this.socket.kind === "invalidated" && this.socket.refused) void this.transport.close();
      this.emit("starting");
      if (this.control) this.wake(true);
      else {
        this.startAttempt = 0;
        if (this.startTimer !== undefined) {
          clearTimeout(this.startTimer);
          this.startTimer = undefined;
        }
        if (this.ready) this.startImmediate = true;
        else if (this.attached) void this.ensure(this.attached.init, this.attached.post);
      }
    },
  };

  readonly auth = {
    pending: (authRequestId: number): boolean => this.authPending?.has(authRequestId) === true,
    result: (request: Extract<WorkerRequest, { op: "auth" }>): void => {
      const pending = this.authPending?.get(request.authRequestId);
      if (!pending) return;
      this.authPending?.delete(request.authRequestId);
      if (request.replaced) {
        // The page replaced the provider this session authenticates with: the session never
        // takes another's token, and replication starts again under the new one.
        pending.reject(
          new EmbeddedError(
            "EMBEDDED_REPLICATION",
            "Browser remote replication auth provider was replaced.",
          ),
        );
        void this.reset();
        return;
      }
      if (request.error) pending.reject(deserializeError(request.error));
      else pending.resolve(request.token ?? null, request.provider);
    },
  };

  /** The socket as the actor drives it; every verb lands on the one socket state held here. */
  readonly transport: RemoteTransportHost = {
    armWake: ({ delayMs }): void => {
      this.disarm();
      this.wakeTimer = setTimeout(() => {
        this.wakeTimer = undefined;
        this.ingress?.wake();
      }, delayMs);
    },
    close: async (): Promise<void> => {
      this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
      this.closed("client closed");
    },
    // A browser `WebSocket` takes no request headers, so the Convex-Client header stays unsent.
    connect: ({ url }): Promise<void> => this.connect(url),
    monotonicMs: getTimerTime,
    nowMs: getTimerTime,
    runStoreJob: (): void => undefined,
    send: async ({ message }): Promise<void> => {
      if (this.socket.kind !== "open" || this.socket.socket.readyState !== WebSocket.OPEN) {
        throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket is not connected");
      }
      try {
        this.socket.socket.send(message);
        this.host.recovery?.active();
      } catch (cause) {
        throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket send failed", { cause });
      }
    },
    sleep: ({ timeoutMs }): Promise<void> =>
      new Promise<void>((resolve) => {
        setTimeout(resolve, timeoutMs);
      }),
    upload: (args) => this.upload(args),
    download: ({ url }) => this.download(url),
  };

  private connect(url: string): Promise<void> {
    return new Promise<void>((resolve, reject) => {
      this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket connect superseded"));
      const socket = new WebSocket(url);
      let settled = false;
      const live = () => this.socket.kind !== "idle" && this.socket.socket === socket;
      const timer = setTimeout(() => {
        if (!live()) return;
        this.gone(
          socket,
          new EmbeddedError(
            "EMBEDDED_REPLICATION",
            `websocket connect timed out after ${this.connectTimeoutMs}ms`,
          ),
        );
        this.discard(socket);
      }, this.connectTimeoutMs);
      const settle = (error?: Error) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (error === undefined) resolve();
        else reject(error);
      };
      this.socket = { kind: "connect", socket, reject: settle };
      socket.onopen = () => {
        if (!live()) return;
        if (this.networkOnline === false) {
          this.socket = { kind: "invalidated", socket, refused: true };
        } else {
          this.socket = { kind: "open", socket };
          this.emit("connected");
        }
        this.host.recovery?.active();
        settle();
      };
      socket.onerror = () => {
        if (!live()) return;
        this.gone(socket, new EmbeddedError("EMBEDDED_REPLICATION", "websocket error"));
        this.closed("websocket error");
      };
      socket.onclose = (event) => {
        if (!live()) return;
        const reason = event.reason || `websocket closed with code ${event.code}`;
        this.gone(socket, new EmbeddedError("EMBEDDED_REPLICATION", reason));
        this.closed(reason);
      };
      socket.onmessage = (event) => {
        if (!live() || typeof event.data !== "string") return;
        this.host.recovery?.active();
        if (this.ingress?.frame(event.data)) this.wake();
        else {
          this.drop(new EmbeddedError("EMBEDDED_CLOSED", ACTOR_ENDED), 1000, ACTOR_ENDED);
          this.closed(ACTOR_ENDED);
        }
      };
    });
  }

  /** The socket is gone: a connect awaiting it rejects; an open one reports offline. */
  private gone(socket: WebSocket, error: Error): void {
    const previous = this.socket;
    if (previous.kind === "idle" || previous.socket !== socket) return;
    this.transfers.abort(error);
    this.transfers = new AbortController();
    this.socket =
      previous.kind === "invalidated" ? { kind: "invalidated", refused: false } : { kind: "idle" };
    if (previous.kind === "connect") previous.reject(error);
    if (previous.kind === "open") this.emit("offline");
  }

  // Lets go of the held socket, if any, settling a connect still awaiting it with `error`.
  private drop(error: Error, code?: number, reason?: string): void {
    const previous = this.socket;
    if (previous.kind === "idle" || previous.socket === undefined) return;
    this.gone(previous.socket, error);
    this.discard(previous.socket, code, reason);
  }

  private closed(reason: string): void {
    this.ingress?.closed(reason);
    this.wake();
  }

  private disarm(): void {
    if (this.wakeTimer === undefined) return;
    clearTimeout(this.wakeTimer);
    this.wakeTimer = undefined;
  }

  // A socket still connecting closes once it opens; closing it earlier is an error in the browser.
  private discard(socket: WebSocket, code?: number, reason?: string): void {
    const close = () => {
      socket.onopen = null;
      try {
        socket.close(code, reason);
      } catch {}
    };
    socket.onclose = null;
    socket.onerror = null;
    socket.onmessage = null;
    if (socket.readyState === WebSocket.CONNECTING) socket.onopen = close;
    else close();
  }

  /**
   * Where an upload's bytes go: an embedded upload URL hands them to the runner; any other URL is
   * posted to the hosted storage endpoint that issued it.
   */
  private async upload(args: {
    uploadUrl: string;
    bytes: Uint8Array;
    contentType?: string;
  }): Promise<{ storageId: string }> {
    const { uploadUrl, bytes, contentType } = args;
    this.host.recovery?.active();
    const owned = new Uint8Array(bytes.byteLength);
    owned.set(bytes);
    const blob = new Blob([owned], contentType ? { type: contentType } : undefined);
    if (UploadToken.decode(uploadUrl) !== undefined) {
      return this.host.runner.upload(uploadUrl, blob);
    }
    const response = await fetch(uploadUrl, {
      body: blob,
      headers: contentType ? { "content-type": contentType } : undefined,
      method: "POST",
      signal: this.transfers.signal,
    });
    const body = await response.text();
    this.host.recovery?.active();
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_REPLICATION",
        `upload POST failed with status ${response.status}: ${body}`,
      );
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(body);
    } catch (cause) {
      throw new EmbeddedError("EMBEDDED_REPLICATION", "upload response was not JSON", { cause });
    }
    const storageId = text(record(parsed)?.storageId);
    if (storageId === undefined)
      throw new EmbeddedError("EMBEDDED_REPLICATION", "upload response missing storageId");
    return { storageId };
  }

  private async download(url: string): Promise<Uint8Array> {
    this.host.recovery?.active();
    const response = await fetch(url, { signal: this.transfers.signal });
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_REPLICATION",
        `download GET failed with status ${response.status}`,
      );
    }
    const bytes = new Uint8Array(await response.arrayBuffer());
    this.host.recovery?.active();
    return bytes;
  }

  private get open(): boolean {
    return this.socket.kind === "open";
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
    const { host } = this;
    this.replication = this.replicationState(reported, detail.error, detail.tick);
    const frame: WorkerFrame = {
      replication: this.replication,
      ...(detail.tick === undefined ? {} : { turned: true }),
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
  }

  // The one derivation of the replication state the page reports, from the loop's lifecycle facts
  // and the tick's pull outcome; the page only applies frames in order.
  private replicationState(
    status: RemoteStatus,
    error: unknown,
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
          remoteClosed(error) && pullError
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
    if (!this.storeChanged && remoteTickChangesStore(tick)) host.recovery?.changed();
    if (tick.pending !== undefined) this.pending = tick.pending;
    // A refusal is reported on the tick it happens; afterwards the driver holds it and the
    // connection reads as it is, since everything else keeps replicating.
    this.pullDiagnostic =
      tick.pullDiagnostics > 0 ? (tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR) : undefined;
    if (remoteTickHasLiveness(tick)) host.recovery?.progress("pull");
    this.arm();
  }

  // A tick the actor delivered outside a pull: the running loop consumes and spans it as its own.
  observe(tick: RemoteTick, eventGeneration: number): void {
    if (eventGeneration !== this.eventGeneration) return;
    if (this.control !== undefined) {
      this.control.tick(tick);
      return;
    }
    describe(this.host.trace, tick, () => consumeRemoteTick(tick, this.host.runner));
    this.apply(tick);
    this.emit(this.status(), {
      generation: eventGeneration,
      tick,
      ...(this.pullDiagnostic === undefined
        ? {}
        : { error: new EmbeddedError("EMBEDDED_REPLICATION", this.pullDiagnostic) }),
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

  /**
   * Holds the pull lane for exactly as long as the actor's own pending owes scope work and a turn
   * can deliver it. A loop waiting out a failed turn's backoff has nothing in flight to supervise:
   * the failure is on the connection, and its next turn holds the lane with a fresh deadline.
   */
  private arm(): void {
    if (this.networkOnline !== false && !this.backoff && remotePendingOwesPull(this.pending)) {
      this.pullDisarm ??= this.host.recovery?.arm("pull");
      return;
    }
    this.pullDisarm?.();
    this.pullDisarm = undefined;
  }

  /** Schedules a pull on the running loop; nothing while the loop is gone or the device offline. */
  wake(immediate = false): void {
    if (this.control === undefined || this.networkOnline === false) return;
    this.control.wake(immediate);
  }

  loop(eventGeneration: number = this.eventGeneration): void {
    const host = this.host;
    const remote = host.store.remote;
    if (!remote) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "Browser remote replication requires a WASM artifact with remote support.",
      );
    }
    this.backoff = false;
    const control = new Replication(
      remote,
      host.runner,
      async () => undefined,
      (frame, tick) => {
        if (tick !== undefined) this.apply(tick);
        const replication = frame.replication;
        this.emit(this.status(replication === undefined ? undefined : { replication, tick }), {
          error:
            replication?.status === "error"
              ? new EmbeddedError("EMBEDDED_REPLICATION", replication.error.message)
              : undefined,
          generation: eventGeneration,
          tick,
        });
      },
      {
        fresh: () => eventGeneration === this.eventGeneration,
        lifecycle: {
          active: () => {
            this.backoff = false;
            this.arm();
          },
          settled: (failed) => {
            this.backoff = failed;
            this.arm();
          },
        },
        paused: () => this.control !== control || this.networkOnline === false,
        terminal: (error) => {
          if (!remoteDeploymentMismatch(error) && !storeReopen(error)) return false;
          this.release();
          return true;
        },
        ended: (error) => {
          if (storeReopen(error)) host.reopen?.(error);
        },
      },
    );
    this.control = control;
    // A store that moved to another identity partition replicates it from a fresh start, as a
    // runtime opened on that partition would.
    this.partitionStop = host.runner.remote?.partition?.subscribe(() => void this.reset());
    this.localStop = host.trace.subscribe((span) => {
      if (Trace.commit(span)?.source !== "local") return;
      this.pending = undefined;
      this.arm();
      this.emit(this.status(), { generation: eventGeneration });
    });
    if (this.socket.kind === "invalidated") {
      void this.transport.close();
      this.socket = { kind: "idle" };
      this.wake(this.networkOnline !== false);
    }
  }

  stop(): void {
    const running = this.control;
    if (running === undefined) return;
    this.control = undefined;
    this.release();
    // The turn in flight catches its own failure and settles nothing once stopped; waiting on it
    // would hold `close` behind a pull that only the socket teardown after this ends.
    void running.stop();
  }

  /** Lets go of what the loop holds outside its control: the commit subscription and the lane. */
  private release(): void {
    this.partitionStop?.();
    this.partitionStop = undefined;
    this.localStop?.();
    this.localStop = undefined;
    this.pullDisarm?.();
    this.pullDisarm = undefined;
  }
}
