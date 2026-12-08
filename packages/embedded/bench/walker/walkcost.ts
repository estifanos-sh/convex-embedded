import type { Value } from "convex/values";

import { Scans } from "./scans";
import { Shapes } from "./shapes";
import { Visits } from "./visits";
import { type Shape, Walked } from "./walked";

interface Counts {
  readonly bytes: number;
  readonly runs: number;
  readonly marks: number;
  readonly owners: number;
  readonly reads: number;
  readonly waves: number;
  readonly written: number;
  readonly chained: number;
  readonly problems: readonly string[];
}

const COUNTERS = [
  ["bytes", "walk answer bytes a record"],
  ["runs", "runs a walk's steps visit a record"],
  ["marks", "marks a walk's steps and renders iterate a record"],
  ["reads", "push reads a record"],
  ["waves", "push read waves a record"],
  ["written", "push documents written a record"],
] as const;

export class WalkCost {
  static async run(shape: Shape, n: number, drained: boolean): Promise<Counts> {
    const walked = await Walked.open(shape);
    if (drained) {
      let seed = 99_991;
      const draw = (below: number): number =>
        (seed = (Math.imul(seed, 1103515245) + 12345) >>> 0) % below;
      for (let c = 2; c <= 4; c++)
        await walked.hosting((): Value => String.fromCodePoint(0x62 + c).repeat(4_097 + c));
      for (let c = 0; c < n; c++) await walked.hosting((held) => Shapes.inserted(held, draw, c));
      await walked.fold();
    }
    const records = walked.records(n);
    const visits = new Visits();
    const paths = await walked.answer(records, false, visits);
    const pushed = await walked.push(records);
    await walked.fold();
    const problems = [
      ...walked.mismatches,
      ...(paths.ended.walk === undefined ? [] : [`the walk ended ${paths.ended.walk}`]),
      ...(paths.walk.length === n ? [] : [`the walk answered ${paths.walk.length} of ${n}`]),
    ];
    return {
      bytes: paths.bytes / n,
      runs: visits.runs / n,
      marks: visits.marks / n,
      owners: visits.owners,
      reads: pushed.reads / n,
      waves: pushed.waves / n,
      written: pushed.written / n,
      chained: paths.walk.filter(({ chained }) => chained).length,
      problems,
    };
  }

  static async lines(only?: string): Promise<{ lines: string[]; flat: boolean }> {
    const n = 200;
    const lines: string[] = [];
    let flat = true;
    for (const [name, shape, drained] of [
      ["text", Shapes.text, false],
      ["edits", Shapes.edits, false],
      ["rich", Shapes.rich, false],
      ["keyed", Shapes.keyed, false],
      ["drain", Shapes.text, true],
      ["toggled marks", Shapes.toggled, false],
    ] as const) {
      if (only !== undefined && name !== only) continue;
      const [small, large] = [
        await WalkCost.run(shape, n, drained),
        await WalkCost.run(shape, 10 * n, drained),
      ];
      const problems = [...small.problems, ...large.problems];
      flat &&= problems.length === 0;
      for (const problem of problems.slice(0, 4)) lines.push(`walk ${name}: ${problem}`);
      if (problems.length > 4) lines.push(`walk ${name}: ${problems.length - 4} more problems`);
      lines.push(`walk ${name}: chained ${small.chained} of ${n}, ${large.chained} of ${10 * n}`);
      for (const [counter, unit] of COUNTERS) {
        const [at, atM] = [small[counter], large[counter]];
        const law = counter === "marks";
        const pass = law
          ? at <= small.runs * Math.max(small.owners, 1) &&
            atM <= large.runs * Math.max(large.owners, 1)
          : atM <= 2 * Math.max(at, 1);
        flat &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "W1", gate: `walk ${name} ${counter} (TS)`, unit, n, m: 10 * n, at: Number(at.toFixed(2)), atM: Number(atM.toFixed(2)), bound: law ? "<= runs x keys x writers" : "<= 2x", pass })}`,
        );
      }
    }
    if (only !== undefined && only !== "prepare") return { lines, flat };
    const [small, large] = [await Scans.visited(n), await Scans.visited(10 * n)];
    const pass = large <= 2 * Math.max(small, 1);
    flat &&= pass;
    lines.push(
      `gate ${JSON.stringify({ item: "W1", gate: "walk prepare scanned, a drain writing its row (TS)", unit: "records a call's prepare scans a record", n, m: 10 * n, at: Number(small.toFixed(2)), atM: Number(large.toFixed(2)), bound: "<= 2x", pass })}`,
    );
    return { lines, flat };
  }
}
