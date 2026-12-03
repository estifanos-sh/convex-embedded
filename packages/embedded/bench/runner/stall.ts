/**
 * The deploy-time waits of a run under the guard its checks use, `EMBEDDED_BENCH_GUARD_MS`: on
 * expiry the wait fails naming the stage it sat in and the last `standing` the component read,
 * so the audit records the run red and moves on.
 */
export class Stall {
  stage = "start";
  standing = "none read";
  readonly #ms: number;

  constructor(ms: number) {
    this.#ms = ms;
  }

  see(standing: string): void {
    if (standing === this.standing) return;
    this.standing = standing;
    console.error(`standing: ${standing} (${this.stage})`);
  }

  async guard<T>(stage: string, work: Promise<T>): Promise<T> {
    this.stage = stage;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<never>((_, failed) => {
      timer = setTimeout(
        () =>
          failed(
            new Error(
              `the deploy-time wait stalled past its guard at ${this.stage}; last standing: ${this.standing}`,
            ),
          ),
        this.#ms,
      );
    });
    try {
      return await Promise.race([work, expired]);
    } finally {
      clearTimeout(timer);
    }
  }
}
