import { Retry } from "../lib/retry";

/**
 * The replication driver's reconnect clock (sans-IO §2.6): Convex's backoff (`Retry`), armed when
 * the driver begins a wait on it (`backoff`) and fired into `retry`. It counts failures in a row
 * until the driver says it synced past them (`synced`), and it runs only while the network is up:
 * the network coming up ends every wait on it in the driver at once, as Convex's client reconnects
 * on `online`, so an arm made while it was down is dropped.
 */
export class Backoff {
  private timer: ReturnType<typeof setTimeout> | undefined;
  private readonly failures = new Retry();
  private online = true;

  constructor(private readonly fire: () => void) {}

  arm(): void {
    if (this.timer !== undefined || !this.online) return;
    this.timer = setTimeout(() => {
      this.timer = undefined;
      this.fire();
    }, this.failures.fail());
  }

  synced(): void {
    this.failures.reset();
  }

  /** The host's network went up or down: either way a wait armed ends, up by the driver's retry. */
  network(online: boolean): void {
    this.online = online;
    this.stop();
  }

  stop(): void {
    if (this.timer === undefined) return;
    clearTimeout(this.timer);
    this.timer = undefined;
  }
}
