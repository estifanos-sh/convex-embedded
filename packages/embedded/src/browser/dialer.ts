import { EmbeddedError } from "../lib/error";
import type { Dialer, Line, LineEvents } from "../storage/socket";

/**
 * A socket dialed at the worker's boot, before the store opens, and what it said before the
 * driver's first dial adopted it: whether it opened, and the frames it carried since.
 */
interface Early {
  readonly url: string;
  readonly socket: WebSocket;
  opened: boolean;
  gone: boolean;
  readonly frames: string[];
}

/**
 * The browser worker's `WebSocket`. It takes no request headers, so the Convex-Client header stays
 * unsent, and it cannot stop reading, so each frame is handed over as it arrives. A socket still
 * connecting closes once it opens: closing it earlier is an error in the browser.
 *
 * The worker dials its deployment as it boots (`early`), so the socket opens while the store
 * does; the driver's first dial of that URL adopts it, and a first dial of another URL, or one
 * after it went, closes it and dials afresh.
 */
export class BrowserDialer implements Dialer {
  private early: Early | undefined;

  /** Dials `deployment`'s sync URL now, for the driver's first dial to adopt. */
  prime(deployment: string): void {
    const url = BrowserDialer.sync(deployment);
    if (url === undefined || this.early !== undefined) return;
    const early: Early = {
      url,
      socket: new WebSocket(url),
      opened: false,
      gone: false,
      frames: [],
    };
    early.socket.onopen = () => {
      early.opened = true;
    };
    early.socket.onerror = () => {
      early.gone = true;
    };
    early.socket.onclose = () => {
      early.gone = true;
    };
    early.socket.onmessage = (event) => {
      if (typeof event.data === "string") early.frames.push(event.data);
    };
    this.early = early;
  }

  dial(_socket: number, url: string, _headers: Record<string, string>, events: LineEvents): Line {
    const early = this.early;
    this.early = undefined;
    if (early !== undefined && early.url === url && !early.gone) return this.adopt(early, events);
    if (early !== undefined) BrowserDialer.line(early.socket).close(1000, "unused");
    const socket = new WebSocket(url);
    BrowserDialer.listen(socket, events);
    return BrowserDialer.line(socket);
  }

  /**
   * Hands the early socket to the driver: what it said before reaches the driver once the dial
   * returns, in the order it happened, as a fresh socket's events would.
   */
  private adopt(early: Early, events: LineEvents): Line {
    const { socket } = early;
    BrowserDialer.listen(socket, events);
    if (early.opened) {
      socket.onopen = null;
      queueMicrotask(() => {
        events.open();
        for (const frame of early.frames) void events.message(frame);
      });
    }
    return BrowserDialer.line(socket);
  }

  private static listen(socket: WebSocket, events: LineEvents): void {
    socket.onopen = () => events.open();
    socket.onerror = () => events.gone("websocket error");
    socket.onclose = (event) =>
      events.gone(event.reason || `websocket closed with code ${event.code}`);
    socket.onmessage = (event) => {
      if (typeof event.data === "string") void events.message(event.data);
    };
  }

  private static line(socket: WebSocket): Line {
    return {
      send: (message) => {
        if (socket.readyState !== WebSocket.OPEN)
          throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket is not connected");
        try {
          socket.send(message);
        } catch (cause) {
          throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket send failed", { cause });
        }
      },
      close: (code, reason) => {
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
      },
    };
  }

  /**
   * The sync URL the core dials for `deployment` (`crates/remote/src/config.rs`, `DeploymentUrl`),
   * or none for one the core refuses.
   */
  private static sync(deployment: string): string | undefined {
    const at = deployment.indexOf("://");
    if (at === -1) return undefined;
    const http = deployment.slice(0, at).toLowerCase();
    const scheme = http === "https" ? "wss" : http === "http" ? "ws" : undefined;
    const authority = deployment.slice(at + 3).replace(/\/$/, "");
    if (scheme === undefined || authority === "" || /[/?#@\\\s]/.test(authority)) return undefined;
    return `${scheme}://${authority}/api/sync`;
  }
}
