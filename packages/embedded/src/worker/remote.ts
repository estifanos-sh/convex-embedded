import { UploadToken } from "../runtime/upload-token";
import { gather, type Incoming, type Outgoing, type Transfer } from "../storage/transfer";
import type { Dialer, Line } from "../storage/socket";
import type { ConnectionFrame } from "../runtime/connection";
import type { Standing } from "../runtime/runner";
import { EmbeddedError, storeReopen } from "../lib/error";
import type { RemoteTransportHost, RemoteTransportIngress } from "../storage/types";
import { type RemoteInit, type WorkerFrame, type WorkerResponse } from "./protocol";
import type { Performers, Worker } from "./runtime";

/** The driver reading this socket's frames has ended, so nothing reads them any more. */
const ACTOR_ENDED = "the replication actor ended";

/**
 * The one socket lifecycle. `idle` holds no socket; `connect` holds one that has not opened and
 * the rejection of the connect awaiting it; `open` holds a live one. Every socket event checks
 * that its socket is still the one held, so a superseded or discarded socket cannot speak for the
 * remote. The core decides when a socket goes: on the network going down, and when it has been
 * silent too long.
 */
export type RemoteSocketState =
  | { kind: "idle" }
  | { kind: "connect"; id: number; socket: Line; reject: (error: Error) => void }
  | { kind: "open"; id: number; socket: Line };

const RANKS: Readonly<Record<Standing, number>> = { standby: 0, held: 1, fresh: 2 };

type Post = (message: WorkerResponse) => void;

/**
 * The worker's side of hosted replication: the socket the core's client runs over, the page
 * whose provider the session takes its tokens from, and the relay of what the core reports to
 * every page. The core owns the session itself: it attaches, pulls, starts again after a failure
 * and derives the one status the pages show (docs/laws/settlement.md, Replication).
 */
export class WorkerRemote {
  socket: RemoteSocketState = { kind: "idle" };
  /** The last replication frame, replayed to a runner that attaches later. */
  frame?: WorkerFrame;
  private attached?: { init: RemoteInit; post: Post };
  /**
   * The standing of the claim that made `attached.post` the session's page: none while it is
   * only the first page to attach, whose session runs under no provider, which the core holds
   * while the store holds an identity, so a leader that took over never authenticates the shared
   * store as its own page's identity before the page whose claim held it re-asserts it.
   */
  private standing: Standing | undefined;
  private key?: string;
  /**
   * The downloads in flight, which the core cancels: a transfer ends by its answer or that
   * event, never by how long it takes, so a large file on a slow link still lands. An upload is
   * never aborted: its answer settles its upload whichever client is running then.
   */
  private readonly downloads = new Map<number, AbortController>();
  /** The core's number for the token provider of the page the session takes its tokens from. */
  private provider = 0;

  private readonly dialer: Dialer;
  private readonly transfer: Transfer;
  private readonly ingress: RemoteTransportIngress;

  constructor(
    private readonly host: Worker,
    { dialer, transfer }: Performers,
  ) {
    this.dialer = dialer;
    this.transfer = transfer;
    this.ingress = host.store.remoteIngress;
    host.runner.connection?.subscribe((frame) => this.relay(frame));
    host.runner.turns.subscribe(() => this.relay({ turned: true }));
    host.store.remote.ended((error) => {
      if (storeReopen(error)) host.reopen?.(error);
    });
  }

  /** Whether replication runs. */
  get active(): boolean {
    return this.attached !== undefined;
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

  /** Replicates for `init`; the session takes its tokens from `post`'s page until another claims it. */
  ensure(init: RemoteInit, post: Post): Promise<void> {
    if (!this.adopt(init)) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient cannot attach to an existing runtime with a different remote configuration.",
      );
    }
    this.attached = { init, post: this.attached?.post ?? post };
    return this.start();
  }

  /** Whether the session takes its tokens from `post`'s page. */
  owns(post: Post): boolean {
    return this.attached?.post === post;
  }

  /**
   * Makes `post`'s page the one the session takes its tokens from, unless a claim of a higher
   * standing holds it; answers whether it does. A session authenticates as one provider, so the
   * core authenticates one bound to another page's provider again under this page's, on the
   * socket it holds.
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
    this.provider = provider;
    this.attached = { init: attached.init, post };
    await this.start();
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
    if (to !== undefined) this.attached = { init: attached.init, post: to };
    return true;
  }

  private async start(): Promise<void> {
    const attached = this.attached;
    if (attached === undefined || this.host.closed) return;
    const { init } = attached;
    try {
      await this.host.store.remote.start({
        ...(this.provider === 0 ? {} : { provider: this.provider }),
        convexClientHeader: init.convexClientHeader,
        moduleGraphHash: init.moduleGraphHash,
        contractId: init.contractId,
        schemaHash: init.schemaHash,
        transport: this.transport,
        url: init.url,
      });
    } catch (error) {
      if (storeReopen(error)) this.host.reopen?.(error);
      throw error;
    }
  }

  /** Ends replication; `closeRemote: false` leaves the store's remote, which is gone, alone. */
  async close(closeRemote = true): Promise<void> {
    this.attached = undefined;
    this.key = undefined;
    if (closeRemote) await this.host.store.remote.close().catch(() => undefined);
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
  }

  /**
   * The device's network hint, which the core follows: down lets go of the socket and holds a
   * start until up, which ends every wait on the reconnect clock at once.
   */
  readonly network = {
    write: (online: boolean): void => {
      void this.host.store.remote.network(online).catch(() => undefined);
    },
  };

  /** Hands every page what the core reported, fenced by this leader's term. */
  private relay(frame: ConnectionFrame & { turned?: true }): void {
    const { host } = this;
    const fenced: WorkerFrame = {
      ...frame,
      ...(host.term === undefined ? {} : { fence: host.term }),
    };
    if (frame.replication !== undefined) this.frame = fenced;
    host.page?.frame(fenced);
  }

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
            this.socket = { kind: "open", id, socket };
            settle();
          },
          gone: (reason) => {
            if (socket === undefined || !live()) return;
            this.gone(socket, new EmbeddedError("EMBEDDED_REPLICATION", reason));
            this.closed(id, reason);
          },
          message: async (text) => {
            if (socket === undefined || !live()) return;
            if (!(await this.ingress.frame(id, text)) && live()) ended();
          },
        },
      );
      this.socket = { kind: "connect", id, socket, reject: settle };
    });
  }

  /** The socket is gone: a connect awaiting it rejects. */
  private gone(socket: Line, error: Error): void {
    const previous = this.socket;
    if (previous.kind === "idle" || previous.socket !== socket) return;
    this.socket = { kind: "idle" };
    if (previous.kind === "connect") previous.reject(error);
  }

  // Lets go of the held socket, if any, settling a connect still awaiting it with `error`.
  private drop(error: Error, code?: number, reason?: string): void {
    const previous = this.socket;
    if (previous.kind === "idle") return;
    this.gone(previous.socket, error);
    this.discard(previous.socket, code, reason);
  }

  private closed(id: number, reason: string): void {
    this.ingress.closed(id, reason);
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
}
