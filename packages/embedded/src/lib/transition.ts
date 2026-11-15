import { reportListenerError } from "./error";
import type { Transition as Law } from "../../../../docs/spec/queries/watches.yaml";

/**
 * The answers one turn of the core published, landing in every watch before any of their
 * subscribers hears ({@link Law}), as Convex's client lands a server transition in its query set
 * before it notifies a listener. Each holder of an answer stages what it lands and defers what it
 * tells its listeners; the transition's end lands every staged answer, then tells them, in the
 * order deferred, once each. One that throws is reported and the rest still run.
 */
export class Transition {
  private readonly staged: Array<() => void> = [];
  private readonly heard = new Set<() => void>();
  private ended = false;

  /** `landed`: the landing the store stood at when the core released the turn, none before any. */
  constructor(readonly landed?: number) {}

  /** Runs `land` at the transition's end before anything deferred, or now when it already ended. */
  stage(land: () => void): void {
    if (this.ended) Transition.run(land);
    else this.staged.push(land);
  }

  /** Runs `hear` at the transition's end, or now when it already ended. */
  defer(hear: () => void): void {
    if (this.ended) Transition.run(hear);
    else this.heard.add(hear);
  }

  /** Ends the transition once `behind` does, the deliveries it waits on, or at once without. */
  end(behind: Promise<void> | undefined): void {
    if (behind === undefined) this.hear();
    else void behind.then(() => this.hear());
  }

  private hear(): void {
    this.ended = true;
    for (const land of this.staged) Transition.run(land);
    this.staged.length = 0;
    for (const hear of this.heard) Transition.run(hear);
    this.heard.clear();
  }

  private static run(call: () => void): void {
    try {
      call();
    } catch (error) {
      reportListenerError(error);
    }
  }
}
