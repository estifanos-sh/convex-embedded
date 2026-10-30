import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Meter } from "./meter";
import type { Cost } from "../../../../docs/spec/sync/reset.md";

/** What a write of a restore placed: its changes' bytes, and the placements a signal ran again. */
export interface Placed {
  readonly changes: number;
  readonly runs: number;
}

/**
 * What a slice of a reset spends ({@link Cost}): Convex's own counts, held under the line past
 * which Convex warns of a transaction near its limits. Every step starts only while the slice holds
 * back what a count read before it says the step can spend, never what a step before it spent; and
 * each reports what it was admitted on beside what it spent on its log line, which the reset check
 * holds.
 */
export class Slice {
  /**
   * {@link Meter.LINE}, and the writes of {@link Meter.STEP} for the writes and schedule after the
   * slice's last step; what the slice reads then is its own (`end`).
   */
  static readonly HELD: Partial<Usage> = Meter.plus(Meter.LINE, {
    documentsWritten: Meter.STEP.documentsWritten,
    bytesWritten: Meter.STEP.bytesWritten,
  });

  /** A row written or deleted before what it holds is known: a whole document. */
  static readonly WHOLE: Partial<Usage> = {
    documentsWritten: 1,
    bytesWritten: LIMITS.documentBytes,
  };

  /**
   * The reads before the next step's count is known, which each step holds back past its own: its
   * loop's next row and the one Convex's stream may read past it, and the two rows a count is read
   * from.
   */
  static readonly AHEAD: Partial<Usage> = Slice.rows(4);

  /** What a slice that has written nothing may write under the line, past what it holds back. */
  static readonly FRESH: Partial<Usage> = {
    documentsWritten: Limit.OF.documentsWritten - (Slice.HELD.documentsWritten ?? 0),
    bytesWritten: Limit.OF.bytesWritten - (Slice.HELD.bytesWritten ?? 0),
  };

  #moved = false;
  /** The bytes of changes the slice's writes placed. */
  #changes = 0;
  /** What the transaction had spent when the step under way began. */
  #mark: Usage | undefined;
  /** What each kind of step was admitted on and spent, for the slice's report. */
  readonly #tallies = new Map<string, Tally>();

  /**
   * `end` is what the slice reads after its last step: the reset's row, `bytes`, read again to
   * schedule the next slice or end the reset, and read again as it is written.
   */
  constructor(
    private readonly meter: Meter,
    bytes: number,
  ) {
    this.#held = Meter.plus(
      Meter.plus(Slice.HELD, Slice.AHEAD),
      Slice.times(Slice.again(bytes), 2),
    );
  }

  readonly #held: Partial<Usage>;

  /** `count` rows read whole, before what they hold is known, each in a range of its own. */
  static rows(this: void, count: number): Partial<Usage> {
    return {
      databaseQueries: count,
      documentsRead: count,
      bytesRead: count * LIMITS.documentBytes,
    };
  }

  /**
   * What reading a row of `bytes` again spends: Convex reads the row a write deletes, patches or
   * replaces, in a range of its own, beside the read that found it.
   */
  static again(this: void, bytes: number): Partial<Usage> {
    return { databaseQueries: 1, documentsRead: 1, bytesRead: bytes };
  }

  /** `each`, `count` times over. */
  static times(this: void, each: Partial<Usage>, count: number): Partial<Usage> {
    return Object.fromEntries(Limit.METRICS.map((metric) => [metric, (each[metric] ?? 0) * count]));
  }

  /** How many parts each spending `each` a step may take beside `beside`, past `HELD` and `AHEAD`. */
  async count(each: Partial<Usage>, beside: Partial<Usage>): Promise<number> {
    return await this.meter.count(each, Meter.plus(this.#held, beside));
  }

  /** Whether a step has moved the reset: a slice none has moved never schedules the next. */
  get moved(): boolean {
    return this.#moved;
  }

  /** Begin a step: what is read from here is its own, the rows its count is read from first. */
  async begin(): Promise<void> {
    this.#mark = await this.meter.used();
  }

  /** Whether a step needing `need` may start: the slice holds it back past `HELD` and `AHEAD`. */
  async admits(need: Partial<Usage>): Promise<boolean> {
    const reserve = Meter.plus(this.#held, need);
    return (await this.meter.shortfall(reserve)) === undefined;
  }

  /**
   * Whether a write placing `changes` bytes stays within what a slice places: a document's, the
   * most one write holds, so a slice's placements cost what one write of one document may.
   */
  places(changes: number): boolean {
    return this.#changes + changes <= LIMITS.documentBytes;
  }

  /**
   * Run the step `name`, admitted on `admitted`, and tally what it spent since it began beside it,
   * and what it placed.
   */
  async run<T>(
    name: string,
    admitted: Partial<Usage>,
    step: () => Promise<T>,
    placed?: (done: T) => Placed,
  ): Promise<T> {
    return await this.#run(name, admitted, step, placed, true);
  }

  /**
   * {@link run} a step that may find nothing left to do: it moves the slice only when it wrote, so
   * a slice of such steps alone schedules no next ({@link Cost}).
   */
  async seek<T>(name: string, admitted: Partial<Usage>, step: () => Promise<T>): Promise<T> {
    return await this.#run(name, admitted, step, undefined, false);
  }

  async #run<T>(
    name: string,
    admitted: Partial<Usage>,
    step: () => Promise<T>,
    placed: ((done: T) => Placed) | undefined,
    moves: boolean,
  ): Promise<T> {
    const done = await step();
    const used = await this.meter.used();
    const mark = this.#mark ?? used;
    const write = placed?.(done);
    this.#changes += write?.changes ?? 0;
    const tally = this.#tallies.get(name) ?? new Tally();
    this.#tallies.set(name, tally);
    tally.add(
      (metric) => admitted[metric] ?? 0,
      (metric) => used[metric] - mark[metric],
      write,
    );
    this.#moved ||= moves || used.documentsWritten > mark.documentsWritten;
    this.#mark = used;
    return done;
  }

  /**
   * Log each kind of step's tally, a line each: Convex keeps a function's first 256 log lines, so
   * a slice of many steps reports their sums, their largest admitted counts and every step that
   * spent past its own.
   */
  report(): void {
    for (const [name, tally] of this.#tallies)
      console.log(`reset ${name} ${JSON.stringify(tally)}`);
  }
}

type Reported = (typeof REPORTED)[number];

const REPORTED = [
  "databaseQueries",
  "documentsRead",
  "bytesRead",
  "documentsWritten",
  "bytesWritten",
] as const;

/** One kind of step's counts over a slice. */
class Tally {
  count = 0;
  readonly admitted = Tally.#zero();
  readonly spent = Tally.#zero();
  /** The most any one step was admitted on, and spent. */
  readonly largest = Tally.#zero();
  readonly most = Tally.#zero();
  /** The least any one step was admitted on over what it spent, where it spent any. */
  readonly least: Partial<Counts> = {};
  /** The steps that spent past what they were admitted on, and the first of them. */
  over = 0;
  first: { readonly admitted: Counts; readonly spent: Counts } | undefined;
  changes = 0;
  runs = 0;

  static #zero(this: void): Counts {
    return {
      databaseQueries: 0,
      documentsRead: 0,
      bytesRead: 0,
      documentsWritten: 0,
      bytesWritten: 0,
    };
  }

  add(
    admitted: (metric: Reported) => number,
    spent: (metric: Reported) => number,
    placed: Placed | undefined,
  ): void {
    this.count += 1;
    let over = false;
    for (const metric of REPORTED) {
      this.admitted[metric] += admitted(metric);
      this.spent[metric] += spent(metric);
      this.largest[metric] = Math.max(this.largest[metric], admitted(metric));
      this.most[metric] = Math.max(this.most[metric], spent(metric));
      if (spent(metric) > admitted(metric)) over = true;
      if (spent(metric) > 0)
        this.least[metric] = Math.min(
          this.least[metric] ?? Number.MAX_VALUE,
          admitted(metric) / spent(metric),
        );
    }
    if (over) {
      this.over += 1;
      this.first ??= {
        admitted: Tally.#counts(admitted),
        spent: Tally.#counts(spent),
      };
    }
    this.changes += placed?.changes ?? 0;
    this.runs += placed?.runs ?? 0;
  }

  static #counts(this: void, of: (metric: Reported) => number): Counts {
    const counts = Tally.#zero();
    for (const metric of REPORTED) counts[metric] = of(metric);
    return counts;
  }
}

type Counts = Record<Reported, number>;
