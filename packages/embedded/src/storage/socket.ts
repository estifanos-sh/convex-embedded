import { EmbeddedError } from "../lib/error";
import { record, text } from "../lib/record";
import { getTimerTime, getWallTime } from "../lib/time";
import type { RemoteStartOptions, RemoteTransportHost } from "./types";

/** The actor reading this socket's frames has ended, so nothing reads them any more. */
const ACTOR_ENDED = "the replication actor ended";

/** Where a socket's frames go: the replication client's ingress channel. */
export interface SocketIngress {
  frame(message: string): Promise<boolean>;
  closed(reason: string): Promise<void>;
  wake(): Promise<void>;
}

/**
 * The replication client's transport over the runtime's own `WebSocket`, `fetch` and timers, for
 * every host but the browser worker (Node, Bun, React Native). The client drives it through the
 * store's host calls, and each frame, close and wake returns through the ingress in the order it
 * happened: a bridge may answer calls concurrently, so each waits for the one before it, and a
 * connect waits for all of them, so nothing a superseded socket said lands after the client resets
 * its channel for the next one.
 */
export class SocketTransport implements RemoteTransportHost {
  private socket?: WebSocket;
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
    // Node's (undici) and Bun's `WebSocket` read request headers from the second argument and
    // React Native's from the third; the WHATWG signature the types declare takes neither.
    const init = { headers: { "Convex-Client": convexClientHeader } };
    const socket: unknown = Reflect.construct(WebSocket, [url, init, init]);
    if (!(socket instanceof WebSocket))
      throw new EmbeddedError("EMBEDDED_RUNTIME", "the host WebSocket did not construct");
    this.socket = socket;
    await new Promise<void>((resolve, reject) => {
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
      const gone = (reason: string) => {
        if (this.socket !== socket) return;
        this.socket = undefined;
        this.abort(new EmbeddedError("EMBEDDED_REPLICATION", reason));
        if (this.pending !== undefined)
          this.pending(new EmbeddedError("EMBEDDED_REPLICATION", reason));
        else this.deliver(() => this.ingress.closed(reason));
      };
      socket.onopen = () => {
        if (this.socket !== socket) return;
        clearTimeout(timer);
        this.pending = undefined;
        resolve();
      };
      socket.onerror = () => gone("websocket error");
      socket.onclose = (event) => gone(event.reason || `websocket closed with code ${event.code}`);
      socket.onmessage = (event) => {
        if (this.socket !== socket || typeof event.data !== "string") return;
        const message = event.data;
        this.deliver(async () => {
          if (await this.ingress.frame(message)) return;
          if (this.socket === socket)
            this.drop(new EmbeddedError("EMBEDDED_CLOSED", ACTOR_ENDED), 1000, ACTOR_ENDED);
          await this.ingress.closed(ACTOR_ENDED);
        });
      };
    });
  }

  async send({ message }: { message: string }): Promise<void> {
    const socket = this.socket;
    if (socket === undefined || socket.readyState !== WebSocket.OPEN) {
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

  async upload(args: {
    bytes: Uint8Array;
    contentType?: string;
    uploadUrl: string;
  }): Promise<{ storageId: string }> {
    const { uploadUrl, bytes, contentType } = args;
    const body = new Uint8Array(bytes.byteLength);
    body.set(bytes);
    const response = await fetch(uploadUrl, {
      body,
      headers: contentType === undefined ? undefined : { "content-type": contentType },
      method: "POST",
      signal: this.transfers.signal,
    });
    const reply = await response.text();
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_REPLICATION",
        `upload POST failed with status ${response.status}: ${reply}`,
      );
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(reply);
    } catch (cause) {
      throw new EmbeddedError("EMBEDDED_REPLICATION", "upload response was not JSON", { cause });
    }
    const storageId = text(record(parsed)?.storageId);
    if (storageId === undefined)
      throw new EmbeddedError("EMBEDDED_REPLICATION", "upload response missing storageId");
    return { storageId };
  }

  async download({ url }: { url: string }): Promise<Uint8Array> {
    const response = await fetch(url, { signal: this.transfers.signal });
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_REPLICATION",
        `download GET failed with status ${response.status}`,
      );
    }
    return new Uint8Array(await response.arrayBuffer());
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
    socket.onopen = null;
    socket.onclose = null;
    socket.onerror = null;
    socket.onmessage = null;
    try {
      socket.close(code, reason);
    } catch {}
  }
}
