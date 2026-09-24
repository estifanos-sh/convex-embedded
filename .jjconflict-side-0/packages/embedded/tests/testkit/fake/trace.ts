import { Trace } from "../../../src/runtime/trace";

/** A trace whose subscription a test draws, to watch what a client does with the subscription. */
export class FakeTrace extends Trace {
  constructor(private readonly drawn: Partial<Pick<Trace, "subscribe">> = {}) {
    super("fake");
  }

  override subscribe(listener: Parameters<Trace["subscribe"]>[0]): () => void {
    return this.drawn.subscribe ? this.drawn.subscribe(listener) : super.subscribe(listener);
  }
}
