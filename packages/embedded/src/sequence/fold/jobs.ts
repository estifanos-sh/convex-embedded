export interface Standing {
  readonly order: number;
  readonly slot: number;
  readonly counter: number;
}

const compare = (a: Standing, b: Standing): number =>
  a.order - b.order || a.slot - b.slot || a.counter - b.counter;

export class Jobs {
  readonly #sorted: Standing[] = [];
  #head = 0;

  #seat(standing: Standing): number {
    let [low, high] = [this.#head, this.#sorted.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const job = this.#sorted[middle];
      if (job !== undefined && compare(job, standing) < 0) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  has(standing: Standing): boolean {
    const job = this.#sorted[this.#seat(standing)];
    return job !== undefined && compare(job, standing) === 0;
  }

  add(standing: Standing): void {
    if (this.has(standing)) return;
    this.#sorted.splice(this.#seat(standing), 0, {
      order: standing.order,
      slot: standing.slot,
      counter: standing.counter,
    });
  }

  after(standing: Standing): Standing | undefined {
    for (let at = this.#seat(standing); at < this.#sorted.length; at++) {
      const job = this.#sorted[at];
      if (job !== undefined && compare(job, standing) > 0) return job;
    }
    return undefined;
  }

  pop(): Standing | undefined {
    const job = this.#sorted[this.#head];
    if (job !== undefined) this.#head += 1;
    return job;
  }

  get ascending(): readonly Standing[] {
    return this.#sorted.slice(this.#head);
  }
}
