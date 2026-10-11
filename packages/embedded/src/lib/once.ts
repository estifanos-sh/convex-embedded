/**
 * Work that runs once: the first `run` starts it, and every call, during it or after, answers
 * that one run. A close is one, so a second close never closes anything again.
 */
export class Once {
  #run: Promise<void> | undefined;

  /** Whether the work has started. */
  get started(): boolean {
    return this.#run !== undefined;
  }

  run(work: () => Promise<void>): Promise<void> {
    this.#run ??= work();
    return this.#run;
  }
}
