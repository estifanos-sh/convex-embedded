import type { Dialer, Line, LineEvents } from "../storage/socket";
import type { Early as EarlyLaw } from "../../../../docs/spec/sync/driver.yaml";

type Said = { kind: "open" } | { kind: "message"; text: string; taken: () => void };

/** A socket dialed before the store opened, holding what it says until a dial adopts it. */
class Early implements LineEvents {
  ended = false;
  readonly line: Line;
  private readonly said: Said[] = [];
  private events: LineEvents | undefined;

  constructor(
    dialer: Dialer,
    readonly url: string,
    headers: Record<string, string>,
  ) {
    this.line = dialer.dial(0, url, headers, this);
  }

  open(): void {
    if (this.events === undefined) this.said.push({ kind: "open" });
    else this.events.open();
  }

  message(text: string): Promise<void> {
    const { events } = this;
    if (events !== undefined) return events.message(text);
    return new Promise((taken) => this.said.push({ kind: "message", text, taken }));
  }

  gone(reason: string, code?: number): void {
    this.ended = true;
    this.events?.gone(reason, code);
  }

  adopt(events: LineEvents): Line {
    queueMicrotask(() => {
      for (const said of this.said.splice(0)) {
        if (said.kind === "open") events.open();
        else void events.message(said.text).finally(said.taken);
      }
      this.events = events;
    });
    return this.line;
  }
}

/** The worker's sockets over its host's `dialer`, the first of which may be dialed early ({@link EarlyLaw}). */
export class PrimedDialer implements Dialer {
  private early: Early | undefined;
  private dialed = false;

  constructor(private readonly dialer: Dialer) {}

  prime(url: string, headers: Record<string, string>): void {
    if (this.dialed || this.early !== undefined) return;
    this.early = new Early(this.dialer, url, headers);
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
    const { early } = this;
    this.early = undefined;
    this.dialed = true;
    return early;
  }
}
