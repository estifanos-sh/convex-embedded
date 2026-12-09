import { reportListenerError } from "./error";
import type { Transition as Law } from "../../../../docs/spec/queries/watches.yaml";

/**
 * The answers one turn of the core published, landing in every watch before any of their
 * subscribers hears ({@link Law}), as Convex's client lands a server transition in its query set
 * before it notifies a listener. Each holder of an answer stages what it lands and defers what it
 * tells its listeners; the transition's end lands every staged answer, then tells them, in the
 * order deferred, once each, and then what waits for all of them, as a worker posting the turn's
 * answers, results and takes to its page in one message. One that throws is reported and the rest
 * still run.
 */
export class Transition {
  private state: TransitionState = { kind: "open", staged: [], heard: new Set(), closing: [] };

  /** `landed`: the landing the store stood at when the core released the turn, none before any. */
  constructor(readonly landed?: number) {}

  /** Runs `land` at the transition's end before anything deferred, or now when it already ended. */
  stage(land: () => void): void {
    if (this.state.kind === "open") this.state.staged.push(land);
    else Transition.run(land);
  }

  /** Runs `hear` at the transition's end, or now when it already ended. */
  defer(hear: () => void): void {
    if (this.state.kind === "open") this.state.heard.add(hear);
    else Transition.run(hear);
  }

  /** Runs `close` once everything deferred has, at the transition's end, or now when it closed. */
  after(close: () => void): void {
    if (this.state.kind === "closed") Transition.run(close);
    else this.state.closing.push(close);
  }

  /** Ends the transition once `behind` does, the deliveries it waits on, or at once without. */
  end(behind: Promise<void> | undefined): void {
    if (behind === undefined) this.hear();
    else void behind.then(() => this.hear());
  }

  private hear(): void {
    if (this.state.kind !== "open") return;
    const { staged, heard, closing } = this.state;
    this.state = { kind: "ended", closing };
    for (const land of staged) Transition.run(land);
    for (const hear of heard) Transition.run(hear);
    for (let close = closing.shift(); close !== undefined; close = closing.shift())
      Transition.run(close);
    this.state = { kind: "closed" };
  }

  private static run(call: () => void): void {
    try {
      call();
    } catch (error) {
      reportListenerError(error);
    }
  }
}

type TransitionState =
  | {
      kind: "open";
      readonly staged: Array<() => void>;
      readonly heard: Set<() => void>;
      readonly closing: Array<() => void>;
    }
  | { kind: "ended"; readonly closing: Array<() => void> }
  | { kind: "closed" };
