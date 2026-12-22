import type { Serial } from "../../../../docs/spec/mutations/nested.yaml";

/** {@link Serial} */
export class Turn {
  #last: Promise<unknown> = Promise.resolve();
  #queued = 0;

  constructor(private readonly owed: { readonly owes: boolean; flush(): Promise<void> }) {}
  queue<T>(begin: () => Promise<T>): Promise<T> {
    this.#queued += 1;
    return new Promise<T>((resolve, reject) => {
      this.#last = this.#last.then(() => {
        const begun = this.owed.flush().then(begin);
        begun.then(resolve, reject);
        return begun.then(this.#settled, this.#settled);
      });
    });
  }

  /** {@link Serial} */
  async settle(): Promise<void> {
    for (let last = this.#last; ; last = this.#last) {
      await last;
      if (last === this.#last) return;
    }
  }

  after<T>(work: () => Promise<T>): Promise<T> {
    return this.#queued === 0 && !this.owed.owes ? work() : this.queue(work);
  }

  readonly #settled = (): undefined => {
    this.#queued -= 1;
    return undefined;
  };
}
