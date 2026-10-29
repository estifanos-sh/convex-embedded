import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Meter } from "./meter";
import type { Cost } from "../../../../docs/spec/sync/reset.md";

/**
 * What a slice of a reset spends ({@link Cost}): Convex's own counts, held under the line past
 * which Convex warns of a transaction near its limits. A slice's first step runs whatever it
 * costs, so every slice moves the reset on; each later one starts only while the slice holds back
 * what it may spend, the most a step before it of the slice spent.
 */
export class Slice {
  /**
   * {@link Meter.LINE}, and {@link Meter.STEP} for the writes and schedule after the slice's last
   * step.
   */
  static readonly HELD: Partial<Usage> = Meter.plus(Meter.LINE, Meter.STEP);

  #fresh = true;
  #most: Partial<Usage> = {};
  /** What the next step was admitted on, and what the transaction had spent before it. */
  #admitted: Partial<Usage> = {};
  #mark: Usage | undefined;

  constructor(private readonly meter: Meter) {}

  get fresh(): boolean {
    return this.#fresh;
  }

  /**
   * Whether a step may start that needs `need` past the most a step before it spent: always for
   * the slice's first.
   */
  async holds(need: Partial<Usage> = {}): Promise<boolean> {
    this.#mark ??= await this.meter.used();
    this.#admitted = this.#fresh ? {} : Meter.plus(this.#most, need);
    if (this.#fresh) return true;
    const reserve = Meter.plus(Meter.plus(Slice.HELD, this.#most), need);
    return (await this.meter.shortfall(reserve)) === undefined;
  }

  /** Whether a step that reads and writes a whole document may start. */
  async room(): Promise<boolean> {
    return await this.holds({
      databaseQueries: 1,
      documentsRead: 1,
      documentsWritten: 1,
      bytesRead: LIMITS.documentBytes,
      bytesWritten: LIMITS.documentBytes,
    });
  }

  /** Count `step`. */
  async run<T>(step: () => Promise<T>): Promise<T> {
    const before = await this.meter.used();
    const done = await step();
    this.#most = Meter.most(this.#most, before, await this.meter.used());
    await this.moved();
    return done;
  }

  /** Count a step not measured: the slice has moved the reset on. */
  async moved(): Promise<void> {
    this.#fresh = false;
    const used = await this.meter.used();
    const mark = this.#mark ?? used;
    const admitted = Object.fromEntries(
      Slice.#REPORTED.map((metric) => [metric, this.#admitted[metric] ?? 0]),
    );
    const spent = Object.fromEntries(
      Slice.#REPORTED.map((metric) => [metric, used[metric] - mark[metric]]),
    );
    console.log(`reset step ${JSON.stringify({ admitted, spent })}`);
    this.#mark = used;
  }

  static readonly #REPORTED = [
    "databaseQueries",
    "documentsRead",
    "bytesRead",
    "documentsWritten",
    "bytesWritten",
  ] as const;
}
