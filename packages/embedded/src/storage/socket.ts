import { EmbeddedError } from "../lib/error";
import { getTimerTime, getWallTime } from "../lib/time";
import type { Incoming, Outgoing, Transfer } from "./transfer";
import type { FileSurface, RemoteStartOptions, RemoteTransportHost } from "./types";

/** The actor reading this socket's frames has ended, so nothing reads them any more. */
const ACTOR_ENDED = "the replication actor ended";

/** Where a socket's frames go: the replication client's ingress channel. */
export interface SocketIngress {
  /** Queues a frame as it is called; resolves once the actor took it, `false` once it ended. */
  frame(message: string): Promise<boolean>;
  closed(reason: string): Promise<void>;
  wake(): Promise<void>;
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
   * frame is read only once the actor took this one and TCP holds the rest back at the server.
   */
  message(text: string): Promise<void>;
  gone(reason: string): void;
}

/** How a host opens its sockets: `ws` on Node and Bun, the platform `WebSocket` elsewhere. */
export interface Dialer {
  dial(url: string, headers: Record<string, string>, events: LineEvents): Line;
}

/**
 * The replication client's transport over a host's sockets (its `Dialer`), `fetch` and timers,
 * for every host but the browser worker (Node, Bun, React Native). The client drives it through the
 * store's host calls. A frame is queued as `frame` is called, so frames land in the order they
 * arrived; a close and a wake return through the ingress in the order they happened, each waiting
 * for the one before it since a bridge may answer calls concurrently, and a connect waits for
 * them, so nothing a superseded socket said lands after the client resets its channel.
 */
export class SocketTransport implements RemoteTransportHost {
  private socket?: Line;
  private pending?: (error: Error) => void;
  private wakeTimer?: ReturnType<typeof setTimeout>;
  private tail: Promise<void> = Promise.resolve();
  /**
   * Aborts the uploads and downloads in flight when the socket they ride beside goes: a transfer
   * ends by its answer or that event, never by how long it takes, so a large file on a slow link
   * still lands.
   */
  private transfers = new AbortController();

  constructor(
    private readonly ingress: SocketIngress,
    private readonly options: Pick<RemoteStartOptions, "operationTimeoutMs">,
    private readonly file: Pick<FileSurface, "append" | "chunk">,
    private readonly transfer: Transfer,
    private readonly dialer: Dialer,
  ) {}

  private get timeoutMs(): number {
    return this.options.operationTimeoutMs ?? 30_000;
  }

  async connect({
    url,
    convexClientHeader,
  }: {
    url: string;
    convexClientHeader: string;
  }): Promise<void> {
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket connect superseded"));
    await this.tail;
    await new Promise<void>((resolve, reject) => {
      let socket: Line | undefined;
      const timer = setTimeout(() => {
        this.drop(
          new EmbeddedError(
            "EMBEDDED_REPLICATION",
            `websocket connect timed out after ${this.timeoutMs}ms`,
          ),
        );
      }, this.timeoutMs);
      this.pending = (error) => {
        clearTimeout(timer);
        this.pending = undefined;
        reject(error);
      };
      socket = this.dialer.dial(
        url,
        { "Convex-Client": convexClientHeader },
        {
          open: () => {
            if (this.socket !== socket) return;
            clearTimeout(timer);
            this.pending = undefined;
            resolve();
          },
          gone: (reason) => {
            if (socket === undefined || this.socket !== socket) return;
            this.socket = undefined;
            this.abort(new EmbeddedError("EMBEDDED_REPLICATION", reason));
            if (this.pending !== undefined)
              this.pending(new EmbeddedError("EMBEDDED_REPLICATION", reason));
            else this.deliver(() => this.ingress.closed(reason));
          },
          // A frame is queued for the actor as it arrives, in order, and answers once the actor
          // took it; it rides no delivery chain, so a connect never waits on a frame.
          message: async (text) => {
            if (socket === undefined || this.socket !== socket) return;
            if (await this.ingress.frame(text)) return;
            if (this.socket === socket)
              this.drop(new EmbeddedError("EMBEDDED_CLOSED", ACTOR_ENDED), 1000, ACTOR_ENDED);
            this.deliver(() => this.ingress.closed(ACTOR_ENDED));
          },
        },
      );
      this.socket = socket;
    });
  }

  async send({ message }: { message: string }): Promise<void> {
    const socket = this.socket;
    if (socket === undefined || this.pending !== undefined) {
      throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket is not connected");
    }
    socket.send(message);
  }

  sleep({ timeoutMs }: { timeoutMs: number }): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, timeoutMs));
  }

  armWake({ delayMs }: { delayMs: number }): void {
    this.disarm();
    this.wakeTimer = setTimeout(() => {
      this.wakeTimer = undefined;
      this.deliver(() => this.ingress.wake());
    }, delayMs);
  }

  async close(): Promise<void> {
    this.disarm();
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
  }

  monotonicMs(): number {
    return getTimerTime();
  }

  nowMs(): number {
    return getWallTime();
  }

  runStoreJob(): void {}

  upload(args: Outgoing): Promise<{ status: number; body: string }> {
    return this.transfer.upload(this.file, args, this.transfers.signal);
  }

  download(args: Incoming): Promise<number> {
    return this.transfer.download(this.file, args, this.transfers.signal);
  }

  /** The ingress calls run one at a time, in order; one that fails is the client's to report. */
  private deliver(call: () => Promise<void>): void {
    this.tail = this.tail.then(call).catch(() => undefined);
  }

  private disarm(): void {
    if (this.wakeTimer === undefined) return;
    clearTimeout(this.wakeTimer);
    this.wakeTimer = undefined;
  }

  /** Lets go of the held socket without reporting it, settling a connect awaiting it with `error`. */
  private abort(error: Error): void {
    this.transfers.abort(error);
    this.transfers = new AbortController();
  }

  private drop(error: Error, code?: number, reason?: string): void {
    const socket = this.socket;
    this.socket = undefined;
    this.pending?.(error);
    this.abort(error);
    if (socket === undefined) return;
    try {
      socket.close(code, reason);
    } catch {}
  }
}
