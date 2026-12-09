import WebSocket from "ws";

import { decodeCloseCode, type Dialer, type Line, type LineEvents } from "../storage/socket";
import type { Ends } from "../../../../docs/spec/sync/driver.yaml";

/**
 * Node's and Bun's sockets, through `ws`: while the driver has not taken a frame the socket stops
 * reading (`pause`, https://github.com/websockets/ws/blob/master/doc/ws.md#websocketpause), so
 * the kernel's receive buffer fills and TCP holds the server's sends back, instead of frames
 * queueing in memory. `ws` may still emit frames it had already parsed when it paused; each is
 * handed over in order, and reading resumes once every one in flight was taken.
 */
export class WsDialer implements Dialer {
  dial(_socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line {
    return new WsLine(new WebSocket(url, { headers }), events);
  }
}

/** {@link Ends} */
class WsLine implements Line {
  private state: { kind: "resumed" } | { kind: "paused"; unread: number } | { kind: "gone" } = {
    kind: "resumed",
  };

  constructor(
    private readonly socket: WebSocket,
    private readonly events: LineEvents,
  ) {
    socket.on("open", () => events.open());
    socket.on("error", () => this.end("websocket error"));
    socket.on("close", (code, reason) => {
      const sent = decodeCloseCode(code);
      this.end(sent === undefined ? `websocket closed with code ${code}` : reason.toString(), sent);
    });
    socket.on("message", (data, binary) => {
      if (binary) return;
      this.pause();
      const text = Array.isArray(data)
        ? Buffer.concat(data).toString("utf8")
        : Buffer.isBuffer(data)
          ? data.toString("utf8")
          : Buffer.from(new Uint8Array(data)).toString("utf8");
      void events.message(text).finally(() => this.taken());
    });
  }

  send(message: string): void {
    this.socket.send(message);
  }

  close(code?: number, reason?: string): void {
    const { socket } = this;
    this.state = { kind: "gone" };
    socket.removeAllListeners();
    socket.on("error", () => undefined);
    // Nothing awaits the server's close frame, and `ws` would hold the thread's exit for it
    // on a 30 s timer when the peer is silent or this socket is paused: the close frame is
    // written, then the connection is destroyed.
    socket.close(code, reason);
    socket.terminate();
  }

  private pause(): void {
    const { state } = this;
    if (state.kind === "gone") return;
    this.state = { kind: "paused", unread: state.kind === "paused" ? state.unread + 1 : 1 };
    this.socket.pause();
  }

  private taken(): void {
    const { state } = this;
    if (state.kind !== "paused") return;
    if (state.unread > 1) {
      this.state = { kind: "paused", unread: state.unread - 1 };
      return;
    }
    this.state = { kind: "resumed" };
    if (this.socket.readyState === WebSocket.OPEN) this.socket.resume();
  }

  private end(reason: string, code?: number): void {
    if (this.state.kind === "gone") return;
    this.state = { kind: "gone" };
    this.events.gone(reason, code);
  }
}
