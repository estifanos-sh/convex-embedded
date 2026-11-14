import { getTimerTime } from "../lib/time";
import { Transport } from "./transport";

export class Marks {
  readonly on = Transport.flag("EMBEDDED_BENCH_WHY");
  readonly #spent = new Map<string, number>();

  now(): number {
    return this.on ? getTimerTime() : 0;
  }

  add(segment: string, since: number): void {
    if (!this.on) return;
    this.#spent.set(segment, (this.#spent.get(segment) ?? 0) + getTimerTime() - since);
  }

  merge(spent: Readonly<Record<string, number>> | undefined, prefix: string): void {
    if (!this.on || spent === undefined) return;
    for (const [segment, ms] of Object.entries(spent))
      this.#spent.set(`${prefix}.${segment}`, (this.#spent.get(`${prefix}.${segment}`) ?? 0) + ms);
  }

  line(...head: readonly (string | number)[]): void {
    if (!this.on) return;
    Transport.why(
      ...head,
      [...this.#spent].map(([segment, ms]) => `${segment}=${ms.toFixed(1)}`).join(" "),
    );
  }
}
