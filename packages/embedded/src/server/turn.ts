import type { Serial } from "../../../../docs/spec/mutations/nested.yaml";

/** {@link Serial} */
export class Turn {
  #last: Promise<unknown> = Promise.resolve();
  #queued = 0;

  /** Settles once every call queued so far settled; it never rejects. */
  get last(): Promise<unknown> {
    return this.#last;
  }

  queue<T>(begin: () => Promise<T>): Promise<T> {
    this.#queued += 1;
    return new Promise<T>((resolve, reject) => {
      this.#last = this.#last.then(() => {
        const begun = new Promise<T>((started) => started(begin()));
        begun.then(resolve, reject);
        return begun.then(this.#settled, this.#settled);
      });
    });
  }

  after<T>(work: () => Promise<T>): Promise<T> {
    return this.#queued === 0 ? work() : this.queue(work);
  }

  readonly #settled = (): undefined => {
    this.#queued -= 1;
    return undefined;
  };
}
