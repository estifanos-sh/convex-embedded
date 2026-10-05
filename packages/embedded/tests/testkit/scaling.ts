import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect } from "vitest";

import { settings } from "./merge/history";

/**
 * The scaling law every counted path obeys (AGENTS.md, Shape: "No path is quadratic"), as
 * `testkit::Scaling` states it in Rust. Hegel draws a workload's shape, a size for every
 * dimension the path could multiply, and one dimension to multiply; the path runs at the shape
 * and again with that dimension `factor` times larger and every other held, and each counter it
 * reports may grow only as that dimension's growth allows, times a logarithmic factor. A failure
 * shrinks to the smallest shape that breaks the law and names the dimension and the counter.
 */

/**
 * `constant`: not at all, but for a counter's slack; `flat`: not at all but for the logarithmic
 * factor; `linear`: at most in proportion.
 */
export type Growth = "constant" | "flat" | "linear";

export interface Dimension {
  readonly name: string;
  readonly low: number;
  readonly high: number;
  readonly growth: Growth;
}

/** A drawn workload: a size for every dimension. */
export type Shape = Readonly<Record<string, number>>;

/** What one run of a path counted: work units, bytes, frames, each under its own name. */
export type Work = Readonly<Record<string, number>>;

export interface ScalingOptions {
  /** How many times larger the drawn dimension grows; ten by default. */
  readonly factor?: number;
  /**
   * A fixed amount per counter beyond its bound: what a run spends whatever its size. A counter
   * takes the slack named for it, else the slack named for its last word.
   */
  readonly slack?: Work;
  /** Counters held level whatever dimension grows, within their slack: a ratio, or work per row. */
  readonly steady?: readonly string[];
}

export class Scaling {
  readonly factor: number;
  readonly slack: Work;
  readonly steady: readonly string[];

  constructor(
    readonly dimensions: readonly Dimension[],
    options: ScalingOptions = {},
  ) {
    expect(dimensions.length, "a scaling law needs a dimension").toBeGreaterThan(0);
    this.factor = options.factor ?? 10;
    this.slack = options.slack ?? {};
    this.steady = options.steady ?? [];
  }

  static constant(name: string, low: number, high: number): Dimension {
    return { name, low, high, growth: "constant" };
  }

  static flat(name: string, low: number, high: number): Dimension {
    return { name, low, high, growth: "flat" };
  }

  static linear(name: string, low: number, high: number): Dimension {
    return { name, low, high, growth: "linear" };
  }

  /** Check the law on `cases` Hegel-drawn shapes; `measure` runs the path at a shape. */
  async run(cases: number, measure: (shape: Shape) => Work | Promise<Work>): Promise<void> {
    await hegel.testAsync((tc) => this.check(tc, measure), settings(cases));
  }

  /** One case: draw a shape and a dimension, measure both shapes and judge every counter. */
  async check(tc: hegel.TestCase, measure: (shape: Shape) => Work | Promise<Work>): Promise<void> {
    const shape: Shape = Object.fromEntries(
      this.dimensions.map(({ name, low, high }) => [
        name,
        tc.draw(gs.integers({ minValue: low, maxValue: high })),
      ]),
    );
    const dimension =
      this.dimensions[tc.draw(gs.integers({ minValue: 0, maxValue: this.dimensions.length - 1 }))];
    if (dimension === undefined) return expect.unreachable("a drawn dimension");
    const size = shape[dimension.name] ?? 0;
    const grown: Shape = { ...shape, [dimension.name]: size * this.factor };
    tc.note(`shape ${Scaling.describe(shape)}; multiplying ${dimension.name} by ${this.factor}`);
    const base = await measure(shape);
    const scaled = await measure(grown);
    const allowed = this.allowed(dimension.growth, size);
    for (const [counter, before] of Object.entries(base)) {
      const after = scaled[counter];
      if (after === undefined) return expect.unreachable(`the scaled run counted ${counter}`);
      const last = counter.split(" ").at(-1) ?? counter;
      const slack = this.slack[counter] ?? this.slack[last] ?? 0;
      const growth = this.steady.includes(counter) || this.steady.includes(last) ? 1 : allowed;
      expect(
        after,
        `${counter} grew from ${before} to ${after} when ${dimension.name} went from ${size} to ` +
          `${size * this.factor} (at most ${growth.toFixed(2)}x plus ${slack}), at ` +
          Scaling.describe(shape),
      ).toBeLessThanOrEqual(growth * before + slack);
    }
    for (const [counter, after] of Object.entries(scaled)) {
      if (counter in base) continue;
      const last = counter.split(" ").at(-1) ?? counter;
      const slack = this.slack[counter] ?? this.slack[last] ?? 0;
      expect(
        after,
        `${counter} counted ${after} when ${dimension.name} went from ${size} to ` +
          `${size * this.factor}, where it counted nothing, at ${Scaling.describe(shape)}`,
      ).toBeLessThanOrEqual(slack);
    }
  }

  /**
   * The growth a dimension allows from `size`: none for a constant one, else its own factor times
   * the logarithmic factor `log(factor * size + 2) / log(size + 2)` an index lookup over it may add.
   */
  allowed(growth: Growth, size: number): number {
    if (growth === "constant") return 1;
    const logarithm = Math.log2(this.factor * size + 2) / Math.log2(size + 2);
    return (growth === "linear" ? this.factor : 1) * logarithm;
  }

  /** The numeric fields of `counts` (a hosted `Cost`, a tally) as counters named `step field`. */
  static named(step: string, counts: object): Work {
    return Object.fromEntries(
      Object.entries(counts).flatMap(([field, value]) =>
        typeof value === "number" ? [[`${step} ${field}`, value]] : [],
      ),
    );
  }

  static describe(shape: Shape): string {
    return Object.entries(shape)
      .map(([name, size]) => `${name}=${size}`)
      .join(", ");
  }
}
