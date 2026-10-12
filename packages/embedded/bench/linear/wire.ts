import type { Dialer, Line, LineEvents } from "../../src/storage/socket";
import { WsDialer } from "../../src/node/socket";

const size = (data: unknown): number => {
  if (typeof data === "string") return Buffer.byteLength(data, "utf8");
  if (data instanceof ArrayBuffer) return data.byteLength;
  if (ArrayBuffer.isView(data)) return data.byteLength;
  if (data instanceof Blob) return data.size;
  return 0;
};

/**
 * The bytes a device's socket sent and received: the embedded device's (`dialer`) and a Convex
 * client's (`socket`, its `webSocketConstructor`), counted as frames' payloads.
 */
export class Wire {
  sent = 0;
  received = 0;

  clear(): void {
    this.sent = 0;
    this.received = 0;
  }

  readonly #count = (sent: number, received: number): void => {
    this.sent += sent;
    this.received += received;
  };

  get dialer(): Dialer {
    const count = this.#count;
    const inner = new WsDialer();
    return {
      dial(url: string, headers: Record<string, string>, events: LineEvents): Line {
        const line = inner.dial(url, headers, {
          open: () => events.open(),
          message: (text: string) => {
            count(0, size(text));
            return events.message(text);
          },
          gone: (reason: string) => events.gone(reason),
        });
        return {
          send: (message) => {
            count(size(message), 0);
            line.send(message);
          },
          close: (code, reason) => line.close(code, reason),
        };
      },
    };
  }

  /** A Convex client's socket class, whose closes `closed` hears before the client does. */
  socket(closed: (event: CloseEvent) => void): typeof WebSocket {
    const count = this.#count;
    return class extends WebSocket {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols);
        this.addEventListener("message", (event) => {
          count(0, size(event.data));
        });
        this.addEventListener("close", closed);
      }

      override send(data: Parameters<WebSocket["send"]>[0]): void {
        count(size(data), 0);
        super.send(data);
      }
    };
  }
}
