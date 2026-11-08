import type { Port } from "./port";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";

const settled = (): undefined => undefined;

/** The port as one `ctx` reaches it, and that `ctx`'s nested calls ({@link Serial}). */
export class Turn implements Port {
  private last: Promise<unknown> = Promise.resolve();
  private running: Promise<unknown> | undefined;

  constructor(private readonly port: Port) {}

  queue<T>(begin: () => Promise<T>): Promise<T> {
    const call = this.last.then(() => {
      const begun = begin();
      const running = begun.then(settled, settled);
      this.running = running;
      void running.then(() => {
        if (this.running === running) this.running = undefined;
      });
      return begun;
    });
    this.last = call.then(settled, settled);
    return call;
  }

  read(op: number, argument: unknown): Promise<unknown> {
    return this.after(() => this.port.read(op, argument));
  }

  write(op: number, argument: unknown): Promise<unknown> {
    return this.after(() => this.port.write(op, argument));
  }

  sync(op: number, argument: unknown): unknown {
    return this.port.sync(op, argument);
  }

  effect(op: number, argument: unknown): Promise<unknown> {
    return this.after(() => this.port.effect(op, argument));
  }

  private after<T>(work: () => Promise<T>): Promise<T> {
    const running = this.running;
    return running === undefined ? work() : running.then(async () => await this.after(work));
  }
}
