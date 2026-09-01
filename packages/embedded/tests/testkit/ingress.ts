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

export interface RecordingIngress extends RemoteTransportIngress {
  readonly signals: IngressSignal[];
  /** Refuse every frame from here on, the way a channel over its input limit does. */
  refuse(): void;
  /** Resolves with the recorded signals once `count` of them have arrived. */
  settled(count: number): Promise<IngressSignal[]>;
}

export function createRecordingIngress(): RecordingIngress {
  const signals: IngressSignal[] = [];
  const waiters: Array<() => void> = [];
  let refusing = false;
  const record = (signal: IngressSignal) => {
    signals.push(signal);
    for (const waiter of waiters.splice(0)) waiter();
  };
  return {
    signals,
    closed: (reason) => record({ kind: "closed", reason }),
    frame: (message) => {
      if (refusing) return false;
      record({ kind: "frame", message });
      return true;
    },
    refuse: () => {
      refusing = true;
    },
    settled: async (count) => {
      while (signals.length < count) {
        await new Promise<void>((woken) => waiters.push(woken));
      }
      return signals;
    },
    wake: () => record({ kind: "wake" }),
  };
}
