import { reportListenerError } from "./error";
import type { Together } from "../../../../docs/spec/queries.yaml";

/** {@link Together} */
export class Transition {
  private state: TransitionState = { kind: "open", staged: [], heard: new Set(), closing: [] };

  /** {@link Together} */
  constructor(readonly landed?: number) {}

  /** {@link Together} */
  stage(land: () => void): void {
    if (this.state.kind === "open") this.state.staged.push(land);
    else Transition.run(land);
  }

  /** {@link Together} */
  defer(hear: () => void): void {
    if (this.state.kind === "open") this.state.heard.add(hear);
    else Transition.run(hear);
  }

  /** {@link Together} */
  after(close: () => void): void {
    if (this.state.kind === "closed") Transition.run(close);
    else this.state.closing.push(close);
  }

  /** {@link Together} */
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
