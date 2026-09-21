import type { ConnectionFrame } from "../runtime/connection";
import type { Span } from "../runtime/trace";

/** The page side of the worker: where spans, connection frames, and settlements go. */
export interface WorkerPage {
  span(span: Span): void;
  frame(frame: ConnectionFrame): void;
  settled(rejected: boolean): void;
  /** Whether any page currently listens to spans; unforwarded spans cost nothing. */
  observed(): boolean;
}

/**
 * The worker's page slot, and the worker trace's upstream. The leader attaches the page after
 * the store opens, so the trace and every frame source hold the slot, not the page.
 */
export class Page {
  constructor(public current?: WorkerPage) {}

  readonly upstream = (span: Span): void => {
    if (this.current?.observed()) this.current.span(span);
  };

  readonly observed = (): boolean => this.current?.observed() === true;

  frame(frame: ConnectionFrame): void {
    this.current?.frame(frame);
  }

  settled(rejected: boolean): void {
    this.current?.settled(rejected);
  }
}
