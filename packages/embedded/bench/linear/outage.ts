import type { Dialer, Line, LineEvents } from "../../src/storage/socket";

/**
 * A device's network: `dialer`'s sockets while it is up; while it is down every dial fails as a
 * connect with no route does, so the device runs offline on a store that knows its deployment.
 */
export class Outage implements Dialer {
  constructor(
    private readonly dialer: Dialer,
    public down: boolean,
  ) {}

  dial(url: string, headers: Record<string, string>, events: LineEvents): Line {
    if (!this.down) return this.dialer.dial(url, headers, events);
    queueMicrotask(() => events.gone("the network is down"));
    return { send: () => {}, close: () => {} };
  }
}
