import { point } from "../point";

export interface Stance {
  readonly order: number;
  readonly slot: number;
  readonly counter: number;
}

const compare = (a: Stance, b: Stance): number =>
  a.order - b.order || a.slot - b.slot || a.counter - b.counter;

export class Jobs {
  readonly #sorted: Stance[] = [];
  #head = 0;

  #seat(standing: Stance): number {
    return point(this.#sorted, (job) => compare(job, standing) < 0, this.#head);
  }

  has(standing: Stance): boolean {
    const job = this.#sorted[this.#seat(standing)];
    return job !== undefined && compare(job, standing) === 0;
  }

  add(standing: Stance): void {
    if (this.has(standing)) return;
    this.#sorted.splice(this.#seat(standing), 0, {
      order: standing.order,
      slot: standing.slot,
      counter: standing.counter,
    });
  }

  after(standing: Stance): Stance | undefined {
    for (let at = this.#seat(standing); at < this.#sorted.length; at++) {
      const job = this.#sorted[at];
      if (job !== undefined && compare(job, standing) > 0) return job;
    }
    return undefined;
  }

  pop(): Stance | undefined {
    const job = this.#sorted[this.#head];
    if (job !== undefined) this.#head += 1;
    return job;
  }

  get ascending(): readonly Stance[] {
    return this.#sorted.slice(this.#head);
  }
}
