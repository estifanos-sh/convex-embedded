import type { Threads } from "../../../src/browser/threads";

/** Threads holding no workers; a test draws only the close it asserts on. */
export class FakePthreads implements Pick<Threads, "close"> {
  constructor(private readonly drawn: Partial<Pick<Threads, "close">> = {}) {}

  close(): void {
    this.drawn.close?.();
  }
}
