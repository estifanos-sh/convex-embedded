import { getTimerTime } from "../lib/time";

export class Spent {
  readonly #spent = new Map<string, number>();

  constructor(readonly on: boolean) {}

  now(): number {
    return this.on ? getTimerTime() : 0;
  }

  add(segment: string, since: number): void {
    if (!this.on) return;
    this.#spent.set(segment, (this.#spent.get(segment) ?? 0) + getTimerTime() - since);
  }

  get wire(): { spent?: Record<string, number> } {
    return this.on ? { spent: Object.fromEntries(this.#spent) } : {};
  }
}
