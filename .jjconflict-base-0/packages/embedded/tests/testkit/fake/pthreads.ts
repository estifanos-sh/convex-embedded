import { PthreadRegistry } from "../../../src/browser/artifact";

/** A pthread registry holding no workers; a test draws only the close it asserts on. */
export class FakePthreads extends PthreadRegistry {
  constructor(private readonly drawn: Partial<Pick<PthreadRegistry, "close">> = {}) {
    super();
  }

  override close(): void {
    this.drawn.close?.();
  }
}
