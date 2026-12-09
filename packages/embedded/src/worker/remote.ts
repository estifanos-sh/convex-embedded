import { UploadToken } from "../client/upload-token";
import { gather, type Inbound, type Outbound, type Transfer } from "../storage/transfer";
import type { Line } from "../storage/socket";
import type { ConnectionFrame } from "../client/connection";
import { EmbeddedError } from "../lib/error";
import type { RemoteTransportHost, RemoteTransportIngress } from "../storage/types";
import type { RemoteInit, WorkerFrame } from "./protocol";
import type { PrimedDialer } from "./dialer";
import type { Primed, Worker } from "./runtime";
import type { Derived } from "../../../../docs/spec/sync/status.yaml";

/** The driver reading this socket's frames has ended, so nothing reads them any more. */

/**
 * The one socket lifecycle. `idle` holds no socket; `connect` holds one that has not opened and
 * the rejection of the connect awaiting it; `open` holds a live one. Every socket event checks
 * that its socket is still the one held, so a superseded or discarded socket cannot speak for the
 * remote. The core decides when a socket goes: on the network going down, and when it has been
 * silent too long.
 */
export type RemoteSocketState =
  | { kind: "idle" }
  | { kind: "dialed"; id: number; attempt: Attempt; opened: boolean }
  | { kind: "connect"; id: number; socket: Line; attempt: Attempt }
  | { kind: "open"; id: number; socket: Line; attempt: Attempt };

interface Attempt {
  readonly resolve: () => void;
  readonly reject: (error: Error) => void;
}

/**
 * The worker's side of hosted replication: the socket the core's client runs over, and the relay
 * of what the core reports to every page. The core owns the session itself: it attaches, pulls,
 * starts again after a failure, judges which page's provider it takes its tokens from, stops once
 * no page replicates, and derives the one status the pages show ({@link Derived}).
 */
export class WorkerRemote {
  socket: RemoteSocketState = { kind: "idle" };
  /** The last replication frame, replayed to a runner that attaches later. */
  frame?: WorkerFrame;
  private key?: string;
  /**
   * The downloads in flight, which the core cancels: a transfer ends by its answer or that
   * event, never by how long it takes, so a large file on a slow link still lands. An upload is
   * never aborted: its answer settles its upload whichever client is running then.
   */
  private readonly downloads = new Map<number, AbortController>();

  private readonly dialer: PrimedDialer;
  private readonly transfer: Transfer;
  private readonly ingress: RemoteTransportIngress;

  constructor(
    private readonly host: Worker,
    { dialer, transfer }: Primed,
  ) {
    this.dialer = dialer;
    this.transfer = transfer;
    this.ingress = host.store.remoteIngress;
    host.runner.connection?.subscribe((frame) => this.relay(frame));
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

  /** Replicates for `init`, answered once the core took it. */
  async ensure(init: RemoteInit): Promise<void> {
    if (!this.adopt(init)) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient cannot attach to an existing runtime with a different remote configuration.",
      );
    }
    if (this.host.closed) return;
    await this.host.store.remote.start({
      convexClientHeader: init.convexClientHeader,
      moduleGraphHash: init.moduleGraphHash,
      contractId: init.contractId,
      schemaHash: init.schemaHash,
      transport: this.transport,
      url: init.url,
    });
  }

  /** Ends replication; `closeRemote: false` leaves the store's remote, which is gone, alone. */
  async close(closeRemote = true): Promise<void> {
    this.key = undefined;
    if (closeRemote) await this.host.store.remote.close().catch(() => undefined);
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
    this.dialer.close();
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
  private relay(frame: ConnectionFrame): void {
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
   * Dials the host's socket. Every close and wake a superseded socket handed the driver reaches it
   * first, so nothing that socket said lands after the client resets its channel.
   */
  private async connect(id: number, url: string, convexClientHeader: string): Promise<void> {
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket connect superseded"));
    return new Promise<void>((resolve, reject) => {
      const attempt: Attempt = { resolve, reject };
      const live = () => this.socket.kind !== "idle" && this.socket.attempt === attempt;
      const ended = (unread: string): void => {
        this.drop(new EmbeddedError("EMBEDDED_CLOSED", unread), 1000, unread);
        this.ingress.closed(id, unread);
      };
      this.socket = { kind: "dialed", id, attempt, opened: false };
      const socket = this.dialer.dial(
        id,
        url,
        { "Convex-Client": convexClientHeader },
        {
          open: () => {
            const { socket: state } = this;
            if (!live()) return;
            if (state.kind === "dialed") this.socket = { ...state, opened: true };
            else if (state.kind === "connect") {
              this.socket = { kind: "open", id, socket: state.socket, attempt };
              resolve();
            }
          },
          gone: (reason, code) => {
            if (!live()) return;
            this.gone(attempt, new EmbeddedError("EMBEDDED_REPLICATION", reason));
            this.ingress.closed(id, reason, code);
          },
          message: async (text) => {
            if (!live()) return;
            const unread = await this.ingress.frame(id, text);
            if (unread !== undefined && live()) ended(unread);
          },
        },
      );
      const { socket: state } = this;
      if (state.kind !== "dialed" || state.attempt !== attempt) return this.discard(socket);
      if (!state.opened) {
        this.socket = { kind: "connect", id, socket, attempt };
        return;
      }
      this.socket = { kind: "open", id, socket, attempt };
      resolve();
    });
  }

  /** The socket is gone: a connect awaiting it rejects. */
  private gone(attempt: Attempt, error: Error): void {
    const previous = this.socket;
    if (previous.kind === "idle" || previous.attempt !== attempt) return;
    this.socket = { kind: "idle" };
    if (previous.kind !== "open") attempt.reject(error);
  }

  // Lets go of the held socket, if any, settling a connect still awaiting it with `error`.
  private drop(error: Error, code?: number, reason?: string): void {
    const previous = this.socket;
    if (previous.kind === "idle") return;
    this.gone(previous.attempt, error);
    if (previous.kind !== "dialed") this.discard(previous.socket, code, reason);
  }

  /** Lets go of `socket`: none of its events reaches this remote again. */
  private discard(socket: Line, code?: number, reason?: string): void {
    try {
      socket.close(code, reason);
    } catch {}
  }

  /** An embedded upload URL hands the file's Blob to the runner, answering as the deployment would. */
  private async upload(upload: Outbound): Promise<{ status: number; body: string }> {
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

  private async download(download: Inbound): Promise<number> {
    const abort = new AbortController();
    this.downloads.set(download.op, abort);
    try {
      return await this.transfer.download(this.host.store.transfer, download, abort.signal);
    } finally {
      this.downloads.delete(download.op);
    }
  }
}
