import { getTimerTime } from "../lib/time";

export class Spent {
  readonly #spent = new Map<string, number>();

  now(): number {
    return getTimerTime();
  }

  add(segment: string, since: number): void {
    this.#spent.set(segment, (this.#spent.get(segment) ?? 0) + getTimerTime() - since);
  }

  get wire(): { spent: Record<string, number> } {
    return { spent: Object.fromEntries(this.#spent) };
  }
}
