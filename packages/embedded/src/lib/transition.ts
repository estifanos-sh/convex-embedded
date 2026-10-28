import type { Transition as Law } from "../../../../docs/spec/queries/watches.yaml";

/**
 * The answers one turn of the core published, landing in every watch before any of their
 * subscribers hears ({@link Law}), as Convex's client lands a server transition in its query set
 * before it notifies a listener. Each holder of an answer lands it at once and defers what it
 * tells its listeners; the transition's end tells them, in the order deferred, once each.
 */
export class Transition {
  private readonly heard = new Set<() => void>();
  private ended = false;

  /** Runs `hear` at the transition's end, or now when it already ended. */
  defer(hear: () => void): void {
    if (this.ended) hear();
    else this.heard.add(hear);
  }

  /** Ends the transition once `behind` does, the deliveries it waits on, or at once without. */
  end(behind: Promise<void> | undefined): void {
    if (behind === undefined) this.hear();
    else void behind.then(() => this.hear());
  }

  private hear(): void {
    this.ended = true;
    for (const hear of this.heard) hear();
    this.heard.clear();
  }
}
