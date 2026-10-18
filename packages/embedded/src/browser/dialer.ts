import { EmbeddedError } from "../lib/error";
import type { Dialer, Line, LineEvents } from "../storage/socket";

/**
 * The browser worker's `WebSocket`. It takes no request headers, so the Convex-Client header stays
 * unsent, and it cannot stop reading, so each frame is handed over as it arrives. A socket still
 * connecting closes once it opens: closing it earlier is an error in the browser.
 */
export class BrowserDialer implements Dialer {
  dial(_socket: number, url: string, _headers: Record<string, string>, events: LineEvents): Line {
    const socket = new WebSocket(url);
    socket.onopen = () => events.open();
    socket.onerror = () => events.gone("websocket error");
    socket.onclose = (event) =>
      events.gone(event.reason || `websocket closed with code ${event.code}`);
    socket.onmessage = (event) => {
      if (typeof event.data === "string") void events.message(event.data);
    };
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
}
