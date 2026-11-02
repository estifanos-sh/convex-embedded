import type { TransactionMetrics } from "convex/server";

import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Meter, WARNING } from "./meter";
import type { Cost, Work } from "../../../../docs/spec/sync/reset.md";

export interface Placed {
  readonly changes: number;
  readonly runs: number;
}

/** {@link Cost}, {@link Work} */
export class Slice {
  static readonly HELD: Partial<Usage> = Meter.plus(Meter.LINE, {
    documentsWritten: Meter.STEP.documentsWritten,
    bytesWritten: Meter.STEP.bytesWritten,
  });

  static readonly WHOLE: Partial<Usage> = {
    documentsWritten: 1,
    bytesWritten: LIMITS.documentBytes,
  };

  static readonly AHEAD: Partial<Usage> = Slice.rows(4);

  static readonly FRESH: Partial<Usage> = {
    documentsWritten: Limit.OF.documentsWritten - (Slice.HELD.documentsWritten ?? 0),
    bytesWritten: Limit.OF.bytesWritten - (Slice.HELD.bytesWritten ?? 0),
  };

  /** Convex's 1 s execution limit, in the microseconds `Kept.work` counts. */
  static readonly TIME = 1_000_000;

  static readonly WORK = (Slice.TIME * WARNING) / 6;

  /** Microseconds for each document a step `Kept.work` does not price writes. */
  static readonly ROW = 40;

  /** Microseconds of a nested call's, which runs on the slice's own execution time. */
  static readonly CALL = 3700;

  #moved = false;
  #work = 0;
  #next = 0;
  #mark: Usage | undefined;
  #metrics: TransactionMetrics | undefined;
  readonly #tallies = new Map<string, Tally>();

  constructor(
    private readonly meter: Meter,
    bytes: number,
  ) {
    this.#held = Meter.plus(
      Meter.plus(Slice.HELD, Slice.AHEAD),
      Slice.times(Slice.again(bytes), 3),
    );
  }

  readonly #held: Partial<Usage>;

  #owed: Partial<Usage> = {};
  #settle: (() => Promise<void>) | undefined;

  get #reserve(): Partial<Usage> {
    return Meter.plus(this.#held, this.#owed);
  }

  get owed(): Partial<Usage> {
    return this.#owed;
  }

  /** Hold `owed` back until `settle`, a step spending it, runs ({@link Cost}). */
  owe(owed: Partial<Usage>, settle: () => Promise<void>): void {
    this.#owed = Meter.plus(this.#owed, owed);
    this.#settle = settle;
  }

  async settle(): Promise<boolean> {
    const settle = this.#settle;
    if (settle === undefined) return false;
    this.#settle = undefined;
    const next = this.#next;
    this.#next = 0;
    await settle();
    this.#owed = {};
    this.#next = next;
    return true;
  }

  static rows(this: void, count: number): Partial<Usage> {
    return {
      databaseQueries: count,
      documentsRead: count,
      bytesRead: count * LIMITS.documentBytes,
    };
  }

  static again(this: void, bytes: number): Partial<Usage> {
    return { databaseQueries: 1, documentsRead: 1, bytesRead: bytes };
  }

  static times(this: void, each: Partial<Usage>, count: number): Partial<Usage> {
    return Object.fromEntries(Limit.METRICS.map((metric) => [metric, (each[metric] ?? 0) * count]));
  }

  async count(each: Partial<Usage>, beside: Partial<Usage>): Promise<number> {
    return await this.meter.count(each, Meter.plus(this.#reserve, beside));
  }

  /** Whether a step has moved the reset: a slice none has moved never schedules the next. */
  get moved(): boolean {
    return this.#moved;
  }

  async begin(): Promise<void> {
    this.#next = 0;
    this.#metrics = await this.meter.metrics();
    this.#mark = Meter.usage(this.#metrics);
  }

  async admits(need: Partial<Usage>, work = 0, settles = true): Promise<boolean> {
    this.#next = work > 0 ? work : Slice.ROW * (need.documentsWritten ?? 0);
    if (this.#moved && this.#work + this.#next > Slice.WORK) return false;
    if ((await this.meter.shortfall(Meter.plus(this.#reserve, need))) === undefined) return true;
    if (!settles || !(await this.settle())) return false;
    return (await this.meter.shortfall(Meter.plus(this.#reserve, need))) === undefined;
  }

  /** Admit `need`, which {@link holds} held beside the rows read for it. */
  held(need: Partial<Usage>): void {
    this.#next = Slice.ROW * (need.documentsWritten ?? 0);
  }

  /** {@link admits} against the metrics {@link begin} read, with no syscall. */
  holds(need: Partial<Usage>): boolean {
    if (!this.#moved || this.#metrics === undefined) return false;
    if (this.#work + Slice.ROW * (need.documentsWritten ?? 0) > Slice.WORK) return false;
    return Meter.short(this.#metrics, Meter.plus(this.#reserve, need)) === undefined;
  }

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
    const tally = this.#tallies.get(name) ?? new Tally();
    this.#tallies.set(name, tally);
    tally.add(
      (metric) => admitted[metric] ?? 0,
      (metric) => used[metric] - mark[metric],
      write,
      this.#next,
    );
    this.#work += this.#next;
    this.#next = 0;
    this.#moved ||= moves || used.documentsWritten > mark.documentsWritten;
    this.#mark = used;
    return done;
  }

  /** One line per kind of step: Convex keeps only a function's first 256 log lines. */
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

class Tally {
  count = 0;
  readonly admitted = Tally.#zero();
  readonly spent = Tally.#zero();
  readonly largest = Tally.#zero();
  readonly most = Tally.#zero();
  /** The least any one step was admitted on over what it spent, where it spent any. */
  readonly least: Partial<Counts> = {};
  over = 0;
  first: { readonly admitted: Counts; readonly spent: Counts } | undefined;
  changes = 0;
  runs = 0;
  work = 0;
  heaviest = 0;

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
    work: number,
  ): void {
    this.count += 1;
    this.work += work;
    this.heaviest = Math.max(this.heaviest, work);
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
