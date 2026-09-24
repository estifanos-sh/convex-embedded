import { Opfs } from "../../../src/browser/opfs";

/** An OPFS that holds no handles; a test draws only the close it asserts on. */
export class FakeOpfs extends Opfs {
  constructor(private readonly drawn: Partial<Pick<Opfs, "close">> = {}) {
    super();
  }

  override close(): void {
    this.drawn.close?.();
  }
}
