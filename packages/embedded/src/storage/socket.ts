import { EmbeddedError } from "../lib/error";
import type { Incoming, Outgoing, Transfer } from "./transfer";
import type { RemoteTransportHost, TransferSurface } from "./types";

/** The driver reading this socket's frames has ended, so nothing reads them any more. */
const DRIVER_ENDED = "the replication driver ended";

/** Where a socket's frames go: the replication driver's inbox, each under the socket's number. */
export interface SocketIngress {
  /** Queues a frame as it is called; resolves once the driver took it, `false` once it ended. */
  frame(socket: number, message: string): Promise<boolean>;
  closed(socket: number, reason: string): void;
}

/** One open socket a `Dialer` made. */
export interface Line {
  send(message: string): void;
  close(code?: number, reason?: string): void;
}

/** What a dialed socket tells its transport, each in the order it happened. */
export interface LineEvents {
  open(): void;
  /**
   * A text frame. A socket that can stop reading does so until the answer settles, so the next
   * frame is read only once the driver took this one and TCP holds the rest back at the server.
   */
  message(text: string): Promise<void>;
  gone(reason: string): void;
}

/**
 * How a host opens its sockets: `ws` on Node and Bun, the platform `WebSocket` elsewhere. `socket`
 * is the driver's number for it, which a host whose socket hands frames to the driver itself
 * (the mobile module's) passes along with each.
 */
export interface Dialer {
  dial(socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line;
}

/**
 * The replication driver's transport over a host's sockets (its `Dialer`) and `fetch`, for every
 * host but a worker's (React Native, and a store opened outside one). The driver drives it through
 * the store's host calls. A frame is queued as `frame` is called, so frames and closes reach the
 * ingress in the order they happened. A connect ends when its socket opens or goes, or when the
 * core's silence clock closes it.
 */
export class SocketTransport implements RemoteTransportHost {
  private socket?: { id: number; line: Line };
  private pending?: (error: Error) => void;
  /**
   * The downloads in flight, which the core cancels: a transfer ends by its answer or that
   * event, never by how long it takes, so a large file on a slow link still lands. An upload is
   * never aborted: its answer settles its upload whichever client is running then.
   */
  private readonly downloads = new Map<number, AbortController>();

  constructor(
    private readonly ingress: SocketIngress,
    private readonly store: TransferSurface,
    private readonly transfer: Transfer,
    private readonly dialer: Dialer,
  ) {}

  async connect({
    socket,
    url,
    convexClientHeader,
  }: {
    socket: number;
    url: string;
    convexClientHeader: string;
  }): Promise<void> {
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket connect superseded"));
    await new Promise<void>((resolve, reject) => {
      let line: Line | undefined;
      this.pending = (error) => {
        this.pending = undefined;
        reject(error);
      };
      const live = (): boolean => line !== undefined && this.socket?.line === line;
      line = this.dialer.dial(
        socket,
        url,
        { "Convex-Client": convexClientHeader },
        {
          open: () => {
            if (!live()) return;
            this.pending = undefined;
            resolve();
          },
          gone: (reason) => {
            if (!live()) return;
            this.socket = undefined;
            if (line !== undefined) this.release(line);
            if (this.pending !== undefined)
              this.pending(new EmbeddedError("EMBEDDED_REPLICATION", reason));
            else this.ingress.closed(socket, reason);
          },
          // A frame is queued for the driver as it arrives, in order, and answers once the
          // driver took it; it rides no delivery chain, so a connect never waits on a frame.
          message: async (text) => {
            if (!live()) return;
            if (await this.ingress.frame(socket, text)) return;
            if (live())
              this.drop(new EmbeddedError("EMBEDDED_CLOSED", DRIVER_ENDED), 1000, DRIVER_ENDED);
            this.ingress.closed(socket, DRIVER_ENDED);
          },
        },
      );
      this.socket = { id: socket, line };
    });
  }

  async send({ socket, message }: { socket: number; message: string }): Promise<void> {
    const held = this.socket;
    if (held === undefined || held.id !== socket || this.pending !== undefined) {
      throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket is not connected");
    }
    held.line.send(message);
  }

  async close({ socket }: { socket: number }): Promise<void> {
    if (this.socket?.id !== socket) return;
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
  }

  /** The client stopped: its socket goes with it. */
  stop(): void {
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
  }

  upload(args: Outgoing): Promise<{ status: number; body: string }> {
    return this.transfer.upload(this.store, args);
  }

  async download(args: Incoming): Promise<number> {
    const abort = new AbortController();
    this.downloads.set(args.op, abort);
    try {
      return await this.transfer.download(this.store, args, abort.signal);
    } finally {
      this.downloads.delete(args.op);
    }
  }

  cancel({ op }: { op: number }): void {
    this.downloads.get(op)?.abort(new EmbeddedError("EMBEDDED_REPLICATION", "download canceled"));
  }

  /** Lets go of the held socket without reporting it, settling a connect awaiting it with `error`. */
  private drop(error: Error, code?: number, reason?: string): void {
    const held = this.socket;
    this.socket = undefined;
    this.pending?.(error);
    if (held !== undefined) this.release(held.line, code, reason);
  }

  private release(line: Line, code?: number, reason?: string): void {
    try {
      line.close(code, reason);
    } catch {}
  }
}
