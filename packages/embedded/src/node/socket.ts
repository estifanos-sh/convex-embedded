import WebSocket from "ws";

import { decodeCloseCode, type Dialer, type Line, type LineEvents } from "../storage/socket";

/**
 * Node's and Bun's sockets, through `ws`: while the driver has not taken a frame the socket stops
 * reading (`pause`, https://github.com/websockets/ws/blob/master/doc/ws.md#websocketpause), so
 * the kernel's receive buffer fills and TCP holds the server's sends back, instead of frames
 * queueing in memory. `ws` may still emit frames it had already parsed when it paused; each is
 * handed over in order, and reading resumes once every one in flight was taken.
 */
export class WsDialer implements Dialer {
  dial(_socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line {
    const socket = new WebSocket(url, { headers });
    let unread = 0;
    socket.on("open", () => events.open());
    socket.on("error", () => events.gone("websocket error"));
    socket.on("close", (code, reason) => {
      const sent = decodeCloseCode(code);
      events.gone(
        sent === undefined ? `websocket closed with code ${code}` : reason.toString(),
        sent,
      );
    });
    socket.on("message", (data, binary) => {
      if (binary) return;
      unread += 1;
      socket.pause();
      const text = Array.isArray(data)
        ? Buffer.concat(data).toString("utf8")
        : Buffer.isBuffer(data)
          ? data.toString("utf8")
          : Buffer.from(new Uint8Array(data)).toString("utf8");
      void events.message(text).finally(() => {
        unread -= 1;
        if (unread === 0 && socket.readyState === WebSocket.OPEN) socket.resume();
      });
    });
    return {
      send: (message) => socket.send(message),
      close: (code, reason) => {
        socket.removeAllListeners();
        socket.on("error", () => undefined);
        // Nothing awaits the server's close frame, and `ws` would hold the thread's exit for it
        // on a 30 s timer when the peer is silent or this socket is paused: the close frame is
        // written, then the connection is destroyed.
        socket.close(code, reason);
        socket.terminate();
      },
    };
  }
}
