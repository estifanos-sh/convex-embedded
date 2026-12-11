import WebSocket from "ws";

import { decodeCloseCode, type Dialer, type Line, type LineEvents } from "../storage/socket";
import type { Ends } from "../../../../docs/spec/sync/driver.yaml";
import type { Paused } from "../../../../docs/spec/runtime/node.yaml";

/** {@link Paused} */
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
    // docs/spec/runtime/node.yaml, Paused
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
