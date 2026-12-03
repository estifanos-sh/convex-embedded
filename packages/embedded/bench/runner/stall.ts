/**
 * The stages of a run, each printed as it begins, and its deploy-time waits under the guard its
 * checks use, `EMBEDDED_BENCH_GUARD_MS`: on expiry the wait's work is aborted (its child killed,
 * its client closed, so the process can end) and the wait fails naming the stage it sat in and the
 * last `standing` the component read, so the audit records the run red and moves on. A run killed
 * by a signal prints the stage it was killed in and exits `128 + signal`: under `lockf` a death by
 * a signal is its bare `EX_SOFTWARE`, 70, with nothing printed.
 */
export class Stall {
  stage = "start";
  standing = "none read";
  readonly #ms: number;

  constructor(ms: number) {
    this.#ms = ms;
  }

  watch(): void {
    for (const [name, number] of [
      ["SIGTERM", 15],
      ["SIGINT", 2],
      ["SIGHUP", 1],
    ] as const)
      process.once(name, () => {
        console.error(`stage: killed by ${name} at ${this.stage}; last standing: ${this.standing}`);
        process.exit(128 + number);
      });
  }

  enter(stage: string): void {
    this.stage = stage;
    console.error(`stage: ${stage}`);
  }

  see(standing: string): void {
    if (standing === this.standing) return;
    this.standing = standing;
    console.error(`standing: ${standing} (${this.stage})`);
  }

  async guard<T>(stage: string, work: (signal: AbortSignal) => Promise<T>): Promise<T> {
    this.enter(stage);
    const aborts = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<never>((_, failed) => {
      timer = setTimeout(() => {
        const stalled = new Error(
          `the deploy-time wait stalled past its guard at ${this.stage}; last standing: ${this.standing}`,
        );
        failed(stalled);
        aborts.abort(stalled);
      }, this.#ms);
    });
    try {
      return await Promise.race([work(aborts.signal), expired]);
    } finally {
      clearTimeout(timer);
    }
  }
}
