import { getTimerTime } from "../lib/time";
import type { RemoteTransportHost, RemoteTransportIngress } from "../storage/types";
import { Debug } from "./debug";
import type { Upload } from "./upload";

const INPUT_ERROR = "websocket transport input limit exceeded";

export interface TransportOptions {
  connectTimeoutMs?: number;
  debug?: Debug;
  /** The remote loop's wake: a frame landed or the socket went away. */
  wake?: () => void;
  /** Liveness for the recovery watchdog: the socket opened, spoke, or was spoken to. */
  active?: () => void;
  /** Progress on the push lane, before and after an upload. */
  progress?: () => void;
  /** The socket opened (`true`) or is gone (`false`). */
  connected?: (connected: boolean) => void;
}

type TransportState =
  | { kind: "idle" }
  | { kind: "connect"; socket: WebSocket; reject: (error: Error) => void }
  | { kind: "open"; socket: WebSocket };

/**
 * The browser's websocket for the remote actor. `idle` holds no socket; `connect` holds one that
 * has not opened, and the rejection of the connect awaiting it; `open` holds a live one. Every
 * socket event checks that its socket is still the one held, so a superseded or discarded socket
 * cannot speak for the transport. An armed wake outlives the socket: it reaches the ingress
 * unless `disarm` cancels it.
 */
export class Transport implements RemoteTransportHost {
  state: TransportState = { kind: "idle" };
  private timer: ReturnType<typeof setTimeout> | undefined;
  private readonly connectTimeoutMs: number;
  private readonly debug: Debug;

  constructor(
    private readonly ingress: RemoteTransportIngress,
    private readonly uploads: Upload,
    private readonly options: TransportOptions = {},
  ) {
    this.connectTimeoutMs = options.connectTimeoutMs ?? 30_000;
    this.debug = options.debug ?? new Debug();
  }

  armWake({ delayMs }: { delayMs: number }): void {
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = undefined;
      this.ingress.wake();
    }, delayMs);
  }

  disarm(): void {
    if (this.timer === undefined) return;
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  async close(): Promise<void> {
    this.debug.write("worker:remote:transport:close");
    this.options.connected?.(false);
    this.drop(new Error("websocket closed during connect"));
    this.closed("client closed");
  }

  connect({ url }: { url: string }): Promise<void> {
    return new Promise<void>((resolve, reject) => {
      this.debug.write("worker:remote:transport:connect:start", { url });
      this.drop(new Error("websocket connect superseded"));
      const socket = new WebSocket(url);
      let settled = false;
      const live = () => this.state.kind !== "idle" && this.state.socket === socket;
      const timer = setTimeout(() => {
        if (!live()) return;
        this.state = { kind: "idle" };
        this.options.connected?.(false);
        rejectOnce(new Error(`websocket connect timed out after ${this.connectTimeoutMs}ms`));
        this.discard(socket);
      }, this.connectTimeoutMs);
      const resolveOnce = () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        this.debug.write("worker:remote:transport:connect:open", { url });
        resolve();
      };
      const rejectOnce = (error: Error) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        this.debug.write("worker:remote:transport:connect:error", { message: error.message, url });
        reject(error);
      };
      this.state = { kind: "connect", socket, reject: rejectOnce };
      socket.onopen = () => {
        if (!live()) return;
        this.state = { kind: "open", socket };
        this.options.connected?.(true);
        this.options.active?.();
        resolveOnce();
      };
      socket.onerror = () => {
        if (!live()) return;
        this.options.connected?.(false);
        this.debug.write("worker:remote:transport:error");
        if (!settled) {
          rejectOnce(new Error("websocket error"));
          return;
        }
        this.closed("websocket error");
      };
      socket.onclose = (event) => {
        if (!live()) return;
        this.options.connected?.(false);
        this.debug.write("worker:remote:transport:closed", {
          code: event.code,
          reason: event.reason,
          wasClean: event.wasClean,
        });
        this.state = { kind: "idle" };
        const reason = event.reason || `websocket closed with code ${event.code}`;
        rejectOnce(new Error(reason));
        this.closed(reason);
      };
      socket.onmessage = (event) => {
        if (!live() || typeof event.data !== "string") return;
        this.debug.write("worker:remote:transport:message", { bytes: event.data.length });
        this.options.active?.();
        if (this.ingress.frame(event.data)) this.options.wake?.();
        else this.refuse(INPUT_ERROR);
      };
    });
  }

  monotonicMs(): number {
    return getTimerTime();
  }

  nowMs(): number {
    return getTimerTime();
  }

  runStoreJob(): void {}

  async send({ message }: { message: string }): Promise<void> {
    if (this.state.kind !== "open" || this.state.socket.readyState !== WebSocket.OPEN) {
      throw new Error("websocket is not connected");
    }
    try {
      this.debug.write("worker:remote:transport:send", { bytes: message.length });
      this.state.socket.send(message);
      this.options.active?.();
    } catch (cause) {
      throw Object.assign(new Error("websocket send failed"), { cause });
    }
  }

  sleep({ timeoutMs }: { timeoutMs: number }): Promise<void> {
    return new Promise<void>((resolve) => {
      setTimeout(resolve, timeoutMs);
    });
  }

  async upload(args: {
    bytes: Uint8Array;
    contentType?: string;
    uploadUrl: string;
  }): Promise<{ storageId: string }> {
    this.debug.write("worker:remote:transport:upload", { bytes: args.bytes.byteLength });
    this.options.progress?.();
    const uploaded = await this.uploads.push(args);
    this.options.progress?.();
    return uploaded;
  }

  // Lets go of the held socket, if any, settling a connect still awaiting it with `error`.
  private drop(error: Error, code?: number, reason?: string): void {
    const previous = this.state;
    if (previous.kind === "idle") return;
    this.state = { kind: "idle" };
    this.discard(previous.socket, code, reason);
    if (previous.kind === "connect") previous.reject(error);
  }

  private refuse(reason: string): void {
    this.debug.write("worker:remote:transport:protocol-error", { reason });
    this.options.connected?.(false);
    this.drop(new Error(reason), 4009, "invalid server message");
    this.closed(reason);
  }

  private closed(reason: string): void {
    this.ingress.closed(reason);
    this.options.wake?.();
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
}
