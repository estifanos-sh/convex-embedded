import { getTimerTime } from "../lib/time";
import { Transport } from "./transport";
import type { Hosted } from "../../../../docs/spec/sync/status.yaml";

/** {@link Hosted} */
export class Marks {
  readonly #spent = new Map<string, number>();

  now(): number {
    return getTimerTime();
  }

  add(segment: string, since: number): void {
    this.#spent.set(segment, (this.#spent.get(segment) ?? 0) + getTimerTime() - since);
  }

  merge(spent: Readonly<Record<string, number>> | undefined, prefix: string): void {
    if (spent === undefined) return;
    for (const [segment, ms] of Object.entries(spent))
      this.#spent.set(`${prefix}.${segment}`, (this.#spent.get(`${prefix}.${segment}`) ?? 0) + ms);
  }

  get record(): Record<string, number> {
    return Object.fromEntries(this.#spent);
  }

  get spent(): { name: string; ms: number }[] {
    return [...this.#spent].map(([name, ms]) => ({ name, ms }));
  }

  line(...head: readonly (string | number)[]): void {
    if (!Transport.BENCH_WHY) return;
    Transport.why(
      ...head,
      [...this.#spent].map(([segment, ms]) => `${segment}=${ms.toFixed(1)}`).join(" "),
    );
  }
}
