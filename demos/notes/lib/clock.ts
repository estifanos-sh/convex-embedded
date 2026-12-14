import { Signal } from "./signal.ts";

type ClockState =
  | { readonly kind: "closed" }
  | { readonly kind: "open"; readonly timer: ReturnType<typeof setTimeout> };

/**
 * The wall time a screen says "12 minutes ago" against, written at each minute's boundary, the
 * finest step `ago` says, so a render reads the time it shows instead of the time it runs at.
 */
export class Clock {
  readonly now = new Signal(Date.now());
  #state: ClockState = { kind: "closed" };

  open(): void {
    if (this.#state.kind === "open") return;
    this.#tick();
  }

  close(): void {
    if (this.#state.kind === "open") clearTimeout(this.#state.timer);
    this.#state = { kind: "closed" };
  }

  readonly #tick = (): void => {
    const now = Date.now();
    this.now.write(now);
    this.#state = { kind: "open", timer: setTimeout(this.#tick, 60_000 - (now % 60_000)) };
  };
}
