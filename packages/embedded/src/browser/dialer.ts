import { EmbeddedError } from "../lib/error";
import { decodeCloseCode, type Dialer, type Line, type LineEvents } from "../storage/socket";
import type { Socket } from "../../../../docs/spec/runtime/browser.yaml";

/** {@link Socket} */
export class BrowserDialer implements Dialer {
  dial(_socket: number, url: string, _headers: Record<string, string>, events: LineEvents): Line {
    const socket = new WebSocket(url);
    BrowserDialer.listen(socket, events);
    return BrowserDialer.line(socket);
  }

  private static listen(socket: WebSocket, events: LineEvents): void {
    socket.onopen = () => events.open();
    socket.onerror = () => events.gone("websocket error");
    socket.onclose = (event) => {
      const code = decodeCloseCode(event.code);
      events.gone(
        code === undefined ? `websocket closed with code ${event.code}` : event.reason,
        code,
      );
    };
    // docs/spec/sync/frames.yaml, Browser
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
        socket.onopen = null;
        socket.onclose = null;
        socket.onerror = null;
        socket.onmessage = null;
        try {
          socket.close(code, reason);
        } catch {}
      },
    };
  }
}
