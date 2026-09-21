/**
 * A {@link RemoteTransportIngress} that records what the browser transport offers it.
 *
 * The real ingress is a Rust channel reachable only from a loaded WASM artifact, so a unit test
 * asserts what the transport hands the actor rather than what the actor later reads.
 */
import type { RemoteTransportIngress } from "../../src/storage/types";

export type IngressSignal =
  | { kind: "closed"; reason: string }
  | { kind: "frame"; message: string }
  | { kind: "wake" };

export class RecordingIngress implements RemoteTransportIngress {
  readonly signals: IngressSignal[] = [];
  private readonly waiters: Array<() => void> = [];
  private refusing = false;

  closed(reason: string): void {
    this.record({ kind: "closed", reason });
  }

  frame(message: string): boolean {
    if (this.refusing) return false;
    this.record({ kind: "frame", message });
    return true;
  }

  wake(): void {
    this.record({ kind: "wake" });
  }

  /** Refuse every frame from here on, the way a channel over its input limit does. */
  refuse(): void {
    this.refusing = true;
  }

  /** Resolves with the recorded signals once `count` of them have arrived. */
  async settled(count: number): Promise<IngressSignal[]> {
    while (this.signals.length < count) {
      await new Promise<void>((woken) => this.waiters.push(woken));
    }
    return this.signals;
  }

  private record(signal: IngressSignal): void {
    this.signals.push(signal);
    for (const waiter of this.waiters.splice(0)) waiter();
  }
}
