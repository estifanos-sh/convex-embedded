import type { Dialer, Line, LineEvents } from "../storage/socket";
import type { Early as EarlyLaw } from "../../../../docs/spec/sync/driver.yaml";

type Said =
  | { kind: "open" }
  | { kind: "message"; text: string; taken: () => void }
  | { kind: "gone"; reason: string; code: number | undefined };

type EarlyState =
  | { kind: "buffered"; said: Said[] }
  | { kind: "handed"; events: LineEvents; said: Said[] }
  | { kind: "adopted"; events: LineEvents }
  | { kind: "gone" };

/** A socket dialed before the store opened, holding what it says until a dial adopts it. */
class Early implements LineEvents {
  readonly line: Line;
  private state: EarlyState = { kind: "buffered", said: [] };

  constructor(
    dialer: Dialer,
    readonly url: string,
    headers: Record<string, string>,
  ) {
    this.line = dialer.dial(0, url, headers, this);
  }

  get ended(): boolean {
    return this.state.kind === "gone";
  }

  open(): void {
    const { state } = this;
    if (state.kind === "adopted") state.events.open();
    else if (state.kind !== "gone") state.said.push({ kind: "open" });
  }

  message(text: string): Promise<void> {
    const { state } = this;
    if (state.kind === "adopted") return state.events.message(text);
    if (state.kind === "gone") return Promise.resolve();
    return new Promise((taken) => state.said.push({ kind: "message", text, taken }));
  }

  gone(reason: string, code?: number): void {
    const { state } = this;
    if (state.kind === "handed") state.said.push({ kind: "gone", reason, code });
    else if (state.kind !== "gone") {
      this.state = { kind: "gone" };
      if (state.kind === "adopted") state.events.gone(reason, code);
    }
  }

  adopt(events: LineEvents): Line {
    const { state } = this;
    if (state.kind !== "buffered") return this.line;
    const handed: EarlyState = { kind: "handed", events, said: state.said };
    this.state = handed;
    queueMicrotask(() => {
      for (const said of handed.said.splice(0)) {
        if (said.kind === "open") events.open();
        else if (said.kind === "message") void events.message(said.text).finally(said.taken);
        else {
          this.state = { kind: "gone" };
          return events.gone(said.reason, said.code);
        }
      }
      this.state = { kind: "adopted", events };
    });
    return this.line;
  }
}

/** The worker's sockets over its host's `dialer`, the first of which may be dialed early ({@link EarlyLaw}). */
export class PrimedDialer implements Dialer {
  private state: { kind: "unprimed" } | { kind: "primed"; early: Early } | { kind: "released" } = {
    kind: "unprimed",
  };

  constructor(private readonly dialer: Dialer) {}

  prime(url: string, headers: Record<string, string>): void {
    if (this.state.kind !== "unprimed") return;
    this.state = { kind: "primed", early: new Early(this.dialer, url, headers) };
  }

  dial(socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line {
    const early = this.release();
    if (early !== undefined && early.url === url && !early.ended) return early.adopt(events);
    early?.line.close(1000, "unused");
    return this.dialer.dial(socket, url, headers, events);
  }

  close(): void {
    this.release()?.line.close(1000, "unused");
  }

  private release(): Early | undefined {
    const { state } = this;
    this.state = { kind: "released" };
    return state.kind === "primed" ? state.early : undefined;
  }
}
