import type { Handouts } from "./handouts";
import type { Port } from "./port";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Asked } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Unreturned } from "../../../../../docs/spec/sync/pages.yaml";

/** {@link Asked} {@link Serial}  */
export class Turn implements Port {
  private last: Promise<unknown> = Promise.resolve();
  private queued = 0;

  constructor(
    private readonly port: Port,
    readonly depth: number,
    readonly handouts: Handouts | undefined,
  ) {}

  /** {@link Unreturned} */
  hand(answer: unknown, key: "row" | "rows" | "page"): void {
    this.handouts?.hand(answer, key, this.depth);
  }

  queue<T>(begin: () => Promise<T>): Promise<T> {
    this.queued += 1;
    return new Promise<T>((resolve, reject) => {
      this.last = this.last.then(() => {
        const begun = new Promise<T>((started) => started(begin()));
        begun.then(resolve, reject);
        return begun.then(this.settled, this.settled);
      });
    });
  }

  read(op: number, argument: unknown): Promise<unknown> {
    return this.after(() => this.port.read(op, argument));
  }

  write(op: number, argument: unknown): Promise<unknown> {
    return this.after(() => this.port.write(op, argument));
  }

  sync(op: number, argument: unknown): unknown {
    return this.port.sync(op, Object.assign({ frame: this.depth }, argument));
  }

  effect(op: number, argument: unknown): Promise<unknown> {
    return this.after(() => this.port.effect(op, argument));
  }

  private readonly settled = (): undefined => {
    this.queued -= 1;
    return undefined;
  };

  /** {@link Serial} */
  private after<T>(work: () => Promise<T>): Promise<T> {
    return this.queued === 0 ? work() : this.queue(work);
  }
}
