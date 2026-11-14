import type { Runs } from "../../../../docs/spec/mutations/replay.yaml";

export type Step<T> = { readonly entry: T } | { readonly stop: string };

/** {@link Runs} */
export class Scan {
  #barren = 0;
  visited = 0;

  async take<T>(
    from: number,
    end: number,
    next: (at: number) => Promise<Step<T>>,
  ): Promise<{ run: T[]; stop: string }> {
    const run: T[] = [];
    if (from < this.#barren) return { run, stop: "barren" };
    for (let at = from; at < end; at += 1) {
      this.visited += 1;
      const step = await next(at);
      if ("stop" in step) return { run, stop: step.stop };
      run.push(step.entry);
    }
    return { run, stop: "end" };
  }

  barren(through: number): void {
    this.#barren = Math.max(this.#barren, through);
  }
}
