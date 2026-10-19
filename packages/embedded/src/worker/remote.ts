import { UploadToken } from "../runtime/upload-token";
import { gather, type Incoming, type Outgoing, type Transfer } from "../storage/transfer";
import type { Dialer, Line } from "../storage/socket";
import type { Standing } from "../runtime/runner";
import type { EmbeddedReplicationConnectionState } from "../runtime/connection";
import { connectionError } from "../runtime/connection";
import {
  consumeRemoteTick,
  describe,
  remoteDiagnostics,
  remotePendingIsEmpty,
  remotePullError,
  Replication,
} from "../runtime/replicate";
import { Trace } from "../runtime/trace";
import { EmbeddedError, remoteClosed, remoteDeploymentMismatch, storeReopen } from "../lib/error";
import type {
  RemotePending,
  RemoteTick,
  RemoteTransportHost,
  RemoteTransportIngress,
} from "../storage/types";
import { type RemoteInit, type WorkerFrame, type WorkerResponse } from "./protocol";
import type { Performers, Worker } from "./runtime";

/** The driver reading this socket's frames has ended, so nothing reads them any more. */
const ACTOR_ENDED = "the replication actor ended";

/**
 * The one socket lifecycle. `idle` holds no socket; `connect` holds one that has not opened and
 * the rejection of the connect awaiting it; `open` holds a live one. Every socket event checks
 * that its socket is still the one held, so a superseded or discarded socket cannot speak for the
 * remote. The core decides when a socket goes: on the network going down, and when it has been
 * silent too long. A socket that opens proves the network, as the `online` event does, since
 * browsers report `offline` while a connection still works; `networkOnline` stays outside
 * because a device property outlives any one connection.
 */
export type RemoteSocketState =
  | { kind: "idle" }
  | { kind: "connect"; id: number; socket: Line; reject: (error: Error) => void }
  | { kind: "open"; id: number; socket: Line };

const RANKS: Readonly<Record<Standing, number>> = { standby: 0, held: 1, fresh: 2 };

type Post = (message: WorkerResponse) => void;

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
  error?: unknown;
  generation?: number;
  tick?: RemoteTick;
}

/**
 * The worker's side of hosted replication: one socket, one pull loop, one event generation, and
 * the one derivation of the replication status it reports. A start that failed, or a client that
 * ended, is started again at once: the core holds the start while the network is down and until
 * its reconnect clock lets it. The actor reaches the socket through `transport`; every tick,
 * whether the actor observed it or the loop pulled it, lands here first and is described from this
 * state alone.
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
  private localStop?: () => void;
  private partitionStop?: () => void;
  /**
   * The downloads in flight, which the core cancels: a transfer ends by its answer or that
   * event, never by how long it takes, so a large file on a slow link still lands. An upload is
   * never aborted: its answer settles its upload whichever client is running then.
   */
  private readonly downloads = new Map<number, AbortController>();
  /** Starts that failed in a row, which the status reads. */
  private failed = 0;
  /** The core's number for the token provider of the page the session takes its tokens from. */
  private provider = 0;

  private readonly dialer: Dialer;
  private readonly transfer: Transfer;

  constructor(
    private readonly host: Worker,
    { dialer, transfer }: Performers,
  ) {
    this.dialer = dialer;
    this.transfer = transfer;
  }

  /** Whether a start is running, or looping. */
  get active(): boolean {
    return this.key !== undefined || this.ready !== undefined || this.control !== undefined;
  }

  /** Adopts `init` as the configuration; `false` when a different one is already adopted. */
  adopt(init: RemoteInit): boolean {
    const key = JSON.stringify({
      moduleGraphHash: init.moduleGraphHash,
      contractId: init.contractId,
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
        "ConvexEmbeddedClient cannot attach to an existing runtime with a different remote configuration.",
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
      const span = host.trace.open("remote.attach", { attempt: this.failed });
      try {
        await this.start(attached.init, eventGeneration);
        host.trace.close(span);
        if (this.stale(eventGeneration)) return;
        this.failed = 0;
        this.emit("started", { generation: eventGeneration });
      } catch (error) {
        host.trace.close(span, error);
        if (this.stale(eventGeneration)) return;
        await this.closeResident();
        if (this.stale(eventGeneration)) return;
        if (ready !== undefined && this.ready === ready) this.ready = undefined;
        this.failed += 1;
        const terminal = remoteDeploymentMismatch(error) || storeReopen(error);
        const status = terminal
          ? "error"
          : this.networkOnline === false
            ? "offline"
            : this.retryStatus();
        this.emit(status, { error, generation: eventGeneration });
        if (storeReopen(error)) host.reopen?.(error);
        if (!terminal && !host.closed) void this.ensure(attached.init, attached.post);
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
  async own(post: Post, standing: Standing, provider: number): Promise<boolean> {
    const attached = this.attached;
    if (attached === undefined) return false;
    // The holder re-claiming keeps the session at the higher of its standings.
    if (attached.post === post && this.standing !== undefined) {
      if (RANKS[standing] > RANKS[this.standing]) this.standing = standing;
    } else if (this.standing !== undefined && RANKS[standing] < RANKS[this.standing]) {
      return false;
    } else {
      this.standing = standing;
    }
    if (attached.post === post && !this.held && this.provider === provider) return true;
    this.provider = provider;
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

  private async start(init: RemoteInit, eventGeneration: number): Promise<void> {
    const host = this.host;
    const { remote } = host.store;
    const { remoteIngress: ingress } = host.store.binding;
    this.ingress = ingress;
    this.pullDiagnostic = undefined;
    await remote.start({
      ...(this.provider === 0 ? {} : { provider: this.provider }),
      convexClientHeader: init.convexClientHeader,
      moduleGraphHash: init.moduleGraphHash,
      contractId: init.contractId,
      schemaHash: init.schemaHash,
      transport: this.transport,
      notify: (tick) => this.observe(tick, eventGeneration),
      url: init.url,
    });
    if (this.stale(eventGeneration)) return;
    const { remoteEnded } = host.store.binding;
    // A client that ends on its own fails every call to it from here on: a fresh one is started
    // in its place at once, which the core holds until its reconnect clock lets it.
    void remoteEnded.then(
      () => {
        if (this.stale(eventGeneration)) return;
        void this.restart(
          new EmbeddedError("EMBEDDED_REPLICATION", "Remote replication actor exited."),
        );
      },
      (error: unknown) => {
        if (this.stale(eventGeneration)) return;
        void this.restart(error);
      },
    );
    // Through the runner, so a session that moves the store to its identity's partition reruns
    // every watch there.
    await (host.runner.remote?.identity.read() ?? remote.identity());
    if (this.stale(eventGeneration)) return;
    this.loop(eventGeneration);
  }

  private async restart(error: unknown): Promise<void> {
    this.error(error);
    const failed = this.failed;
    const attached = this.attached;
    const closing = this.close();
    if (attached !== undefined) {
      this.adopt(attached.init);
      this.attached = attached;
    }
    await closing;
    if (this.host.closed) return;
    if (this.ready) return;
    this.failed = failed + 1;
    if (remoteDeploymentMismatch(error) || storeReopen(error)) {
      this.emit("error", { error });
      if (storeReopen(error)) this.host.reopen?.(error);
      return;
    }
    this.emit(this.networkOnline === false ? "offline" : this.retryStatus(), { error });
    if (attached !== undefined) void this.ensure(attached.init, attached.post);
  }

  private closeResident(): Promise<void> {
    if (this.closing) return this.closing;
    const closed = this.host.store.remote.close().catch(() => undefined);
    const closing = closed.finally(() => {
      if (this.closing === closing) this.closing = undefined;
    });
    this.closing = closing;
    return closing;
  }

  // A start that failed once and retries reads as a restart. One that keeps failing has failed
  // twice in a row; then the failure is the state, and its message is what a page shows.
  private retryStatus(): RemoteStatus {
    return this.failed > 1 ? "error" : "starting";
  }

  /** Tears the replication down; `closeRemote: false` leaves the store's remote for the caller. */
  async close(closeRemote = true): Promise<void> {
    this.stop();
    this.eventGeneration += 1;
    this.eventSequence = 0;
    const previous = this.socket;
    this.socket = { kind: "idle" };
    if (previous.kind !== "idle") {
      if (previous.kind === "connect")
        previous.reject(
          new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"),
        );
      this.discard(previous.socket);
    }
    this.pending = undefined;
    this.ready = undefined;
    this.attached = undefined;
    this.failed = 0;
    this.key = undefined;
    this.pullDiagnostic = undefined;
    if (closeRemote) await this.closeResident();
  }

  /**
   * The device's network hint, which the core follows: down lets go of the socket and holds a
   * start until up, which ends every wait on the reconnect clock at once.
   */
  readonly network = {
    write: (online: boolean): void => {
      this.networkOnline = online;
      void this.host.store.remote.network(online).catch(() => undefined);
      if (!online) {
        this.emit("offline");
        return;
      }
      this.emit("starting");
      if (this.control === undefined && this.ready === undefined && this.attached)
        void this.ensure(this.attached.init, this.attached.post);
    },
  };

  /** The socket as the driver drives it; every verb lands on the one socket state held here. */
  readonly transport: RemoteTransportHost = {
    close: async ({ socket }): Promise<void> => {
      if (this.current !== socket) return;
      this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
    },
    connect: ({ socket, url, convexClientHeader }): Promise<void> =>
      this.connect(socket, url, convexClientHeader),
    send: async ({ socket, message }): Promise<void> => {
      if (this.socket.kind !== "open" || this.socket.id !== socket)
        throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket is not connected");
      this.socket.socket.send(message);
    },
    upload: (args) => this.upload(args),
    download: (args) => this.download(args),
    cancel: ({ op }) =>
      this.downloads.get(op)?.abort(new EmbeddedError("EMBEDDED_REPLICATION", "download canceled")),
  };

  /** The driver's number for the socket held, if one is. */
  private get current(): number | undefined {
    return this.socket.kind === "idle" ? undefined : this.socket.id;
  }

  /**
   * Dials the host's socket. Every close and wake a superseded socket handed the actor reaches it
   * first, so nothing that socket said lands after the client resets its channel.
   */
  private async connect(id: number, url: string, convexClientHeader: string): Promise<void> {
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket connect superseded"));
    return new Promise<void>((resolve, reject) => {
      let socket: Line | undefined;
      let settled = false;
      const live = () =>
        socket !== undefined && this.socket.kind !== "idle" && this.socket.socket === socket;
      // The handshake ends by the socket's own `open`, `error` or `close`, never by how long it
      // takes, as Convex's client waits on its `WebSocket`.
      const settle = (error?: Error) => {
        if (settled) return;
        settled = true;
        if (error === undefined) resolve();
        else reject(error);
      };
      // A frame is queued for the actor as it arrives, in order; a socket that can stop reading
      // waits for the actor to take it, so TCP holds the rest back at the server.
      const ended = (): void => {
        this.drop(new EmbeddedError("EMBEDDED_CLOSED", ACTOR_ENDED), 1000, ACTOR_ENDED);
        this.closed(id, ACTOR_ENDED);
      };
      socket = this.dialer.dial(
        id,
        url,
        { "Convex-Client": convexClientHeader },
        {
          open: () => {
            if (socket === undefined || !live()) return;
            this.networkOnline = true;
            this.socket = { kind: "open", id, socket };
            this.emit("connected");
            settle();
          },
          gone: (reason) => {
            if (socket === undefined || !live()) return;
            this.gone(socket, new EmbeddedError("EMBEDDED_REPLICATION", reason));
            this.closed(id, reason);
          },
          message: async (text) => {
            if (socket === undefined || !live()) return;
            const taken = this.ingress?.frame(id, text);
            if (taken === undefined) return ended();
            if (!(await taken) && live()) ended();
          },
        },
      );
      this.socket = { kind: "connect", id, socket, reject: settle };
    });
  }

  /** The socket is gone: a connect awaiting it rejects; an open one reports offline. */
  private gone(socket: Line, error: Error): void {
    const previous = this.socket;
    if (previous.kind === "idle" || previous.socket !== socket) return;
    this.socket = { kind: "idle" };
    if (previous.kind === "connect") previous.reject(error);
    if (previous.kind === "open") this.emit("offline");
  }

  // Lets go of the held socket, if any, settling a connect still awaiting it with `error`.
  private drop(error: Error, code?: number, reason?: string): void {
    const previous = this.socket;
    if (previous.kind === "idle") return;
    this.gone(previous.socket, error);
    this.discard(previous.socket, code, reason);
  }

  private closed(id: number, reason: string): void {
    this.ingress?.closed(id, reason);
  }

  /** Lets go of `socket`: none of its events reaches this remote again. */
  private discard(socket: Line, code?: number, reason?: string): void {
    try {
      socket.close(code, reason);
    } catch {}
  }

  /** An embedded upload URL hands the file's Blob to the runner, answering as the deployment would. */
  private async upload(upload: Outgoing): Promise<{ status: number; body: string }> {
    const { transfer } = this.host.store;
    if (UploadToken.decode(upload.uploadUrl) !== undefined) {
      const stored = await this.host.runner.upload(
        upload.uploadUrl,
        await gather(transfer, upload),
      );
      return { status: 200, body: JSON.stringify(stored) };
    }
    return await this.transfer.upload(transfer, upload);
  }

  private async download(download: Incoming): Promise<number> {
    const abort = new AbortController();
    this.downloads.set(download.op, abort);
    try {
      return await this.transfer.download(this.host.store.transfer, download, abort.signal);
    } finally {
      this.downloads.delete(download.op);
    }
  }

  private get open(): boolean {
    return this.socket.kind === "open";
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
    if (tick.pending !== undefined) this.pending = tick.pending;
    // A refusal is reported on the tick it happens; afterwards the driver holds it and the
    // connection reads as it is, since everything else keeps replicating.
    this.pullDiagnostic = remotePullError(tick);
  }

  // A tick the actor delivered outside a pull: the running loop consumes and spans it as its own.
  observe(tick: RemoteTick, eventGeneration: number): void {
    if (eventGeneration !== this.eventGeneration) return;
    if (this.control !== undefined) {
      this.control.tick(tick);
      return;
    }
    describe(this.host.trace, tick, () => consumeRemoteTick(tick, this.host.runner));
    // A diagnostic a later turn of the same delivery already cleared is still reported once.
    const cleared =
      remotePullError(tick) === undefined ? remoteDiagnostics(tick).at(-1) : undefined;
    if (cleared !== undefined) {
      this.emit("error", {
        generation: eventGeneration,
        tick,
        error: new EmbeddedError("EMBEDDED_REPLICATION", cleared),
      });
    }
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

  /** Schedules a pull on the running loop; nothing while the loop is gone or the device offline. */
  wake(): void {
    if (this.control === undefined || this.networkOnline === false) return;
    this.control.wake();
  }

  loop(eventGeneration: number = this.eventGeneration): void {
    const host = this.host;
    const remote = host.store.remote;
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
      this.emit(this.status(), { generation: eventGeneration });
    });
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

  /** Lets go of what the loop holds outside its control: its subscriptions. */
  private release(): void {
    this.partitionStop?.();
    this.partitionStop = undefined;
    this.localStop?.();
    this.localStop = undefined;
  }
}
