/** One open socket a `Dialer` made. */
export interface Line {
  send(message: string): void;
  close(code?: number, reason?: string): void;
}

/** What a dialed socket tells its transport, each in the order it happened. */
export interface LineEvents {
  open(): void;
  /**
   * A text frame. A socket that can stop reading does so until the answer settles, so the next
   * frame is read only once the driver took this one and TCP holds the rest back at the server.
   */
  message(text: string): Promise<void>;
  gone(reason: string): void;
}

/**
 * How a host opens its sockets: `ws` on Node and Bun, the platform `WebSocket` elsewhere. `socket`
 * is the driver's number for it, which a host whose socket hands frames to the driver itself
 * (the mobile module's) passes along with each.
 */
export interface Dialer {
  dial(socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line;
}
