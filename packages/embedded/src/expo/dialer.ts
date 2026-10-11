import { errorMessage } from "../lib/error";
import type { Dialer, Line, LineEvents } from "../storage/socket";
import type { NativeStoreObject } from "./runtime";

/**
 * The replication client's sockets on iOS and Android, owned by the module (URLSession's
 * WebSocket task, OkHttp's WebSocket): it hands each frame to the client from its own reader
 * thread and reads the next only once the client took it, so a slow client leaves frames in the
 * TCP connection rather than in memory, and no frame passes through JavaScript. Only the socket
 * opening and its end cross back, as `open` and `gone`.
 */
export class NativeDialer implements Dialer {
  private next = 1;

  constructor(private readonly native: NativeStoreObject) {}

  dial(url: string, headers: Record<string, string>, events: LineEvents): Line {
    const id = this.next++;
    this.native
      .socketOpen(id, url, headers)
      .then(() => {
        events.open();
        return this.native.socketGone(id);
      })
      .then(
        (reason) => events.gone(reason),
        (error: unknown) => events.gone(errorMessage(error)),
      );
    return {
      send: (message) => this.native.socketSend(id, message),
      close: (code, reason) => this.native.socketClose(id, code ?? 1000, reason ?? ""),
    };
  }
}
