const size = (data: unknown): number => {
  if (typeof data === "string") return Buffer.byteLength(data, "utf8");
  if (data instanceof ArrayBuffer) return data.byteLength;
  if (ArrayBuffer.isView(data)) return data.byteLength;
  if (data instanceof Blob) return data.size;
  return 0;
};

/**
 * The bytes a device's socket sent and received: the embedded device's (`taps`) and a Convex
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

  /** The device's frames as its store's thread hands them over, counted as they cross. */
  get taps(): { sent: (text: string) => void; received: (text: string) => void } {
    return {
      sent: (text) => this.#count(size(text), 0),
      received: (text) => this.#count(0, size(text)),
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
