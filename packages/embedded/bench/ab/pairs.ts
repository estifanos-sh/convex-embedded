/**
 * The two sides of one candidate move over the same input: `a` the path the product runs today,
 * `b` the one that would replace it. Each runs one operation and answers what it produced, which
 * `same` compares once before timing, so a move is measured only while both sides agree.
 */
export interface Pair {
  readonly a: () => unknown;
  readonly b: () => unknown;
  /** Whether the two sides' answers are one answer; checked once, before timing. */
  readonly same?: (a: unknown, b: unknown) => boolean;
  /** What one operation of each side moves across the host's boundary to the store, in bytes. */
  readonly crossed?: { readonly a: number; readonly b: number };
  /** Releases what `open` made. */
  readonly close?: () => Promise<void>;
}

/** A candidate move: the workload it serves and how it builds its pair on a host. */
export interface Case<H> {
  readonly name: string;
  /** The operation the pass belongs to: a keystroke, a list append or a page read. */
  readonly workload: "text" | "items" | "page";
  open(host: H): Promise<Pair>;
}

/** One side's per-operation times, in microseconds. */
export interface Side {
  readonly median: number;
  readonly p25: number;
  readonly p75: number;
  /** What one operation allocates on the host's heap, in bytes, where the host counts it. */
  readonly allocated?: number;
  readonly crossed?: number;
}

/** A pair measured on one host: each side, and the paired differences `b − a` per round. */
export interface Paired {
  readonly case: string;
  readonly workload: string;
  readonly host: string;
  readonly rounds: number;
  /** Operations a sample times, so a sample spans many ticks of the host's clock. */
  readonly reps: number;
  readonly a: Side;
  readonly b: Side;
  /** The median paired difference, `b − a`, and its distribution-free 95% interval, in µs. */
  readonly diff: { readonly median: number; readonly low: number; readonly high: number };
  /** `b`'s change against `a`, from the median paired difference. */
  readonly change: number;
  /** `faster` or `slower` when the interval excludes zero, `neutral` otherwise. */
  readonly verdict: "faster" | "slower" | "neutral";
  readonly error?: string;
}

/** What the host measures with: its monotonic clock, in ms, and its heap's allocation counter. */
export interface Meter {
  readonly now: () => number;
  readonly allocated?: () => number;
}

/**
 * Runs a pair as interleaved single operations in one process, so both sides meet the same core,
 * caches, JIT state and load: every round times `reps` operations of each side back to back, the
 * order alternating round by round, and the verdict is read from the per-round differences, not
 * from two runs' medians, which a loaded machine drifts apart by more than most moves are worth.
 */
export class Pairs {
  constructor(
    private readonly meter: Meter,
    private readonly rounds = 300,
    private readonly warm = 40,
    /** The shortest a sample may be, in ms, beside a hundred ticks of the host's clock. */
    private readonly span = 1,
  ) {}

  async run<H>(host: string, test: Case<H>, on: H): Promise<Paired> {
    const pair = await test.open(on);
    try {
      const a = await pair.a();
      const b = await pair.b();
      if (pair.same !== undefined && !pair.same(a, b))
        return this.failed(host, test, "the two sides answered differently");
      for (let round = 0; round < this.warm; round += 1) await this.round(pair, 1, round);
      const reps = await this.reps(pair);
      const as: number[] = [];
      const bs: number[] = [];
      const allocations: [number, number][] = [];
      for (let round = 0; round < this.rounds; round += 1) {
        const [ta, tb, aa, ab] = await this.round(pair, reps, round);
        as.push((1000 * ta) / reps);
        bs.push((1000 * tb) / reps);
        if (aa !== undefined && ab !== undefined) allocations.push([aa / reps, ab / reps]);
      }
      const diffs = bs.map((tb, at) => tb - (as[at] ?? 0));
      const diff = Pairs.interval(diffs);
      const ma = Pairs.quantile(as, 0.5);
      return {
        case: test.name,
        workload: test.workload,
        host,
        rounds: this.rounds,
        reps,
        a: this.side(
          as,
          allocations.map(([x]) => x),
          pair.crossed?.a,
        ),
        b: this.side(
          bs,
          allocations.map(([, y]) => y),
          pair.crossed?.b,
        ),
        diff,
        change: ma === 0 ? 0 : diff.median / ma,
        verdict: diff.high < 0 ? "faster" : diff.low > 0 ? "slower" : "neutral",
      };
    } catch (error) {
      return this.failed(host, test, error instanceof Error ? error.message : String(error));
    } finally {
      await pair.close?.();
    }
  }

  /**
   * The median and its distribution-free 95% interval: the order statistics `k` in from either
   * end, `k` the most values that leave each tail of Binomial(n, 1/2) at most 2.5%, summed
   * exactly (in logs, so a long run does not underflow).
   */
  static interval(values: readonly number[]): { median: number; low: number; high: number } {
    const sorted = [...values].sort((x, y) => x - y);
    const n = sorted.length;
    let k = 0;
    let tail = 0;
    let log = -n * Math.LN2;
    for (let at = 0; at < n; at += 1) {
      tail += Math.exp(log);
      if (tail > 0.025) break;
      k = at;
      log += Math.log((n - at) / (at + 1));
    }
    return {
      median: Pairs.quantile(sorted, 0.5, true),
      low: sorted[k] ?? 0,
      high: sorted[n - 1 - k] ?? 0,
    };
  }

  static quantile(values: readonly number[], q: number, sorted = false): number {
    const ordered = sorted ? values : [...values].sort((x, y) => x - y);
    if (ordered.length === 0) return 0;
    const at = (ordered.length - 1) * q;
    const low = Math.floor(at);
    const high = Math.ceil(at);
    return (ordered[low] ?? 0) + ((ordered[high] ?? 0) - (ordered[low] ?? 0)) * (at - low);
  }

  private side(times: readonly number[], allocated: readonly number[], crossed?: number): Side {
    return {
      median: Pairs.quantile(times, 0.5),
      p25: Pairs.quantile(times, 0.25),
      p75: Pairs.quantile(times, 0.75),
      ...(allocated.length === 0 ? {} : { allocated: Pairs.quantile(allocated, 0.5) }),
      ...(crossed === undefined ? {} : { crossed }),
    };
  }

  /**
   * How many operations a sample times: enough that the faster side spans `span` ms and a hundred
   * ticks of the clock, whose resolution browsers coarsen.
   */
  private async reps(pair: Pair): Promise<number> {
    const span = Math.max(this.span, 100 * this.tick());
    let reps = 1;
    for (;;) {
      const [ta, tb] = await this.round(pair, reps, 0);
      if (Math.min(ta, tb) >= span || reps >= 1 << 16) return reps;
      reps *= 2;
    }
  }

  /** The smallest step the clock moves by. */
  private tick(): number {
    const { now } = this.meter;
    let smallest = Number.POSITIVE_INFINITY;
    for (let sample = 0; sample < 20; sample += 1) {
      const start = now();
      let next = now();
      while (next === start) next = now();
      smallest = Math.min(smallest, next - start);
    }
    return smallest;
  }

  /** One round: `reps` operations of each side, `a` first on even rounds and `b` first on odd. */
  private async round(
    pair: Pair,
    reps: number,
    round: number,
  ): Promise<[number, number, number | undefined, number | undefined]> {
    const first = round % 2 === 0 ? pair.a : pair.b;
    const second = round % 2 === 0 ? pair.b : pair.a;
    const [t1, a1] = await this.time(first, reps);
    const [t2, a2] = await this.time(second, reps);
    return round % 2 === 0 ? [t1, t2, a1, a2] : [t2, t1, a2, a1];
  }

  private async time(side: () => unknown, reps: number): Promise<[number, number | undefined]> {
    const { now, allocated } = this.meter;
    const before = allocated?.();
    const start = now();
    for (let at = 0; at < reps; at += 1) {
      const answer = side();
      if (answer instanceof Promise) await answer;
    }
    const elapsed = now() - start;
    const after = allocated?.();
    return [elapsed, before === undefined || after === undefined ? undefined : after - before];
  }

  private failed<H>(host: string, test: Case<H>, error: string): Paired {
    const none = { median: 0, p25: 0, p75: 0 };
    return {
      case: test.name,
      workload: test.workload,
      host,
      rounds: 0,
      reps: 0,
      a: none,
      b: none,
      diff: { median: 0, low: 0, high: 0 },
      change: 0,
      verdict: "neutral",
      error,
    };
  }
}
