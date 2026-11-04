export interface Standing {
  readonly order: number;
  readonly slot: number;
  readonly counter: number;
}

export interface Job extends Standing {
  whole: boolean;
  readonly ops: Set<number>;
}

const compare = (a: Standing, b: Standing): number =>
  a.order - b.order || a.slot - b.slot || a.counter - b.counter;

export class Jobs {
  readonly #sorted: Job[] = [];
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

  get(standing: Standing): Job | undefined {
    const job = this.#sorted[this.#seat(standing)];
    return job !== undefined && compare(job, standing) === 0 ? job : undefined;
  }

  entry(standing: Standing): Job {
    const at = this.#seat(standing);
    const held = this.#sorted[at];
    if (held !== undefined && compare(held, standing) === 0) return held;
    const job: Job = {
      order: standing.order,
      slot: standing.slot,
      counter: standing.counter,
      whole: false,
      ops: new Set(),
    };
    this.#sorted.splice(at, 0, job);
    return job;
  }

  whole(after: Standing): Job | undefined {
    for (let at = this.#seat(after); at < this.#sorted.length; at++) {
      const job = this.#sorted[at];
      if (job !== undefined && job.whole && compare(job, after) > 0) return job;
    }
    return undefined;
  }

  pop(): Job | undefined {
    const job = this.#sorted[this.#head];
    if (job !== undefined) this.#head += 1;
    return job;
  }

  get ascending(): readonly Job[] {
    return this.#sorted.slice(this.#head);
  }
}
