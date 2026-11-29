/** A count of children that may run at once: a task past the count waits for a running one to end. */
export class Slots {
  private running = 0;
  private readonly waiting: (() => void)[] = [];

  private readonly count: number;

  constructor(count: number) {
    this.count = count;
  }

  async run<T>(task: () => Promise<T>): Promise<T> {
    if (this.running >= this.count) await new Promise<void>((wake) => this.waiting.push(wake));
    else this.running += 1;
    try {
      return await task();
    } finally {
      const next = this.waiting.shift();
      if (next === undefined) this.running -= 1;
      else next();
    }
  }
}
