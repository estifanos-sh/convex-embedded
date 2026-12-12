import type { Dialer, Line, LineEvents } from "../storage/socket";
import type { Dialed } from "../../../../docs/spec/runtime/client.yaml";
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

/** {@link Dialed} {@link EarlyLaw} */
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
      if (state.kind === "buffered") Early.release(state.said);
      else state.events.gone(reason, code);
    }
  }

  adopt(events: LineEvents): Line {
    const { state } = this;
    if (state.kind !== "buffered") return this.line;
    const handed: EarlyState = { kind: "handed", events, said: state.said };
    this.state = handed;
    for (;;) {
      const said = handed.said.shift();
      if (said === undefined) {
        this.state = { kind: "adopted", events };
        return this.line;
      }
      if (said.kind === "open") events.open();
      else if (said.kind === "message") void events.message(said.text).finally(said.taken);
      else {
        this.state = { kind: "gone" };
        Early.release(handed.said);
        events.gone(said.reason, said.code);
        return this.line;
      }
    }
  }

  private static release(said: Said[]): void {
    for (const item of said.splice(0)) if (item.kind === "message") item.taken();
  }
}

// docs/engineering/shape.yaml, Ports
/** {@link Dialed} {@link EarlyLaw} */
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
