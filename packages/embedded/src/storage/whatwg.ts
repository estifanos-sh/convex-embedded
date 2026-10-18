import { EmbeddedError } from "../lib/error";
import type { Dialer, Line, LineEvents } from "./socket";

/**
 * The platform's WHATWG `WebSocket` (React Native's). It has no way to stop reading, so a frame
 * waits on the driver where it lands; the server's single-flighted transitions bound how many.
 */
export class WhatwgDialer implements Dialer {
  dial(_socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line {
    // React Native's `WebSocket` reads request headers from its third argument, Node's (undici)
    // and Bun's from the second; the WHATWG signature the types declare takes neither.
    const init = { headers };
    const socket: unknown = Reflect.construct(WebSocket, [url, init, init]);
    if (!(socket instanceof WebSocket))
      throw new EmbeddedError("EMBEDDED_RUNTIME", "the host WebSocket did not construct");
    socket.onopen = () => events.open();
    socket.onerror = () => events.gone("websocket error");
    socket.onclose = (event) =>
      events.gone(event.reason || `websocket closed with code ${event.code}`);
    socket.onmessage = (event) => {
      if (typeof event.data === "string") void events.message(event.data);
    };
    return {
      send: (message) => socket.send(message),
      close: (code, reason) => {
        socket.onopen = null;
        socket.onclose = null;
        socket.onerror = null;
        socket.onmessage = null;
        socket.close(code, reason);
      },
    };
  }
}
