import type { Attempt, Failure } from "./failure.ts";
import { Signal } from "./signal.ts";

type Ran =
  | Exclude<Attempt, { readonly kind: "asked" }>
  | { readonly kind: "asked"; readonly serial: number };

/**
 * A screen's submit (`state`): idle, asked until its write answers, or failed with what to say.
 * Each run is numbered, and only the latest one's answer settles it: an earlier run's answers
 * nothing.
 */
export class Submission {
  readonly state = new Signal<Ran>({ kind: "idle" });
  #serial = 0;

  /** @param decode What a refusal says, as the screen's {@link Failures} method reads it. */
  constructor(private readonly decode: (error: unknown) => Failure) {}

  /** Asks `write`: answers whether it was written; a refusal stays as the failed state. */
  async run(write: Promise<unknown>): Promise<boolean> {
    const serial = ++this.#serial;
    this.state.write({ kind: "asked", serial });
    try {
      await write;
      this.#settle(serial, { kind: "idle" });
      return true;
    } catch (error) {
      this.#settle(serial, { kind: "failed", failure: this.decode(error) });
      return false;
    }
  }

  /** Forgets a refusal, as a screen closed over it does. */
  clear(): void {
    if (this.state.get().kind === "failed") this.state.write({ kind: "idle" });
  }

  #settle(serial: number, next: Exclude<Ran, { readonly kind: "asked" }>): void {
    const now = this.state.get();
    if (now.kind === "asked" && now.serial === serial) this.state.write(next);
  }
}
