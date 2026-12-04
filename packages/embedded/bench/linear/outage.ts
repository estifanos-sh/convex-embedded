import type { Dialer, Line, LineEvents } from "../../src/storage/socket";

/**
 * A device's network: `dialer`'s sockets while it is up; while it is down every dial fails as a
 * connect with no route does, so the device runs offline on a store that knows its deployment.
 * While it is `held` a dial goes out only when {@link Outage.raise} ends the hold, so no socket
 * event reaches the core before then.
 */
export class Outage implements Dialer {
  /** Ends each socket the network carries, as a lost route does. */
  private readonly live = new Set<(reason: string, code?: number) => void>();
  /** The dials the hold keeps, each sent at the raise unless its line closed first. */
  private readonly waiting: (() => void)[] = [];

  constructor(
    private readonly dialer: Dialer,
    public down: boolean,
    private held: boolean,
  ) {}

  dial(socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line {
    if (this.down) {
      queueMicrotask(() => events.gone("the network is down"));
      return { send: () => {}, close: () => {} };
    }
    if (this.held) {
      let line: Line | undefined;
      let closed = false;
      this.waiting.push(() => {
        if (!closed) line = this.carry(socket, url, headers, events);
      });
      return {
        send: (message) => line?.send(message),
        close: (code, reason) => {
          closed = true;
          line?.close(code, reason);
        },
      };
    }
    return this.carry(socket, url, headers, events);
  }

  /** Brings the network up, sending every dial the hold kept. */
  raise(): void {
    this.down = false;
    this.held = false;
    for (const dial of this.waiting.splice(0)) dial();
  }

  private carry(
    socket: number,
    url: string,
    headers: Record<string, string>,
    events: LineEvents,
  ): Line {
    let cut = false;
    const end = (reason: string, code?: number) => {
      cut = true;
      line.close();
      events.gone(reason, code);
    };
    const line = this.dialer.dial(socket, url, headers, {
      open: () => events.open(),
      message: (text) => events.message(text),
      gone: (reason, code) => {
        this.live.delete(end);
        events.gone(reason, code);
      },
    });
    this.live.add(end);
    return {
      send: (message) => {
        if (!cut) line.send(message);
      },
      close: (code, reason) => {
        this.live.delete(end);
        line.close(code, reason);
      },
    };
  }

  /** Takes the network down and ends every socket it carries. */
  cut(): void {
    this.down = true;
    this.end("the network is down");
  }

  /** Ends every socket it carries as the deployment closes one, by a close frame. */
  close(code: number, reason: string): void {
    this.end(reason, code);
  }

  private end(reason: string, code?: number): void {
    const live = [...this.live];
    this.live.clear();
    for (const end of live) end(reason, code);
  }
}
