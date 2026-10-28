import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Predicted } from "../../../docs/spec/runtime/limits/transactions.yaml";

const fill = makeFunctionReference<"mutation">("ceilings:fill");

/** One write's size: rows of `bytes` characters, the last of `last`. */
type Size = { rows: number; bytes: number; last: number };

/**
 * A family of writes ordered by one number, `at(x)`, between `low` and `high`, whose replay meets
 * a limit somewhere between: `bytes` grows its last row of fifteen whole ones of a million
 * characters, which the replay reads again past the 16 MiB it may read; `rows` adds empty rows,
 * each of which the replay files, past the index ranges it may read. Where a write's ids fall
 * among the deployment's pages of 32 moves its cost by one page, which `page` covers: the device's
 * ceiling holds within it of where the dry runs found it, whatever counters the next write mints.
 */
const SHAPES: { name: string; low: number; high: number; page: number; at: (x: number) => Size }[] =
  [
    {
      name: "bytes",
      low: 0,
      high: 1_000_000,
      page: 4096,
      at: (last) => ({ rows: 16, bytes: 1_000_000, last }),
    },
    { name: "rows", low: 1, high: 8000, page: 2, at: (rows) => ({ rows, bytes: 0, last: 0 }) },
  ];

type Verdicts = {
  /** The largest write the device's dry runs ran. */
  device: number;
  /** How the deployment settled the write a page under it, and how the device met one over it. */
  under: string;
  over: string;
  /** The largest write the deployment applies, when it refused the device's. */
  deployment?: number;
};

/**
 * The `ceiling` product check: {@link Predicted}, against the private backend
 * `run.ts --venue backend` deployed the bench's application to, with one device on the addon in
 * this process. For each shape, the device's ceiling is found by dry runs, which throw once their
 * inserts are in and so write nothing: the largest write the device runs. The write a page under
 * it, pushed, must be applied by the deployment (its replay within every limit), and the write a
 * page over it must be refused on the device, typed `limitExceeded`, writing nothing. A deployment
 * that refuses the device's write is red; the check then finds the deployment's own ceiling by
 * pushes, so the report names how far the device's prediction fell short.
 *
 * The run is bounded by `EMBEDDED_BENCH_GUARD_MS`. It writes `PREFIX.backend.SCALE.ceiling.json`
 * and exits 1 when red.
 */
export class CeilingCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "ceiling");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const device = new Replica(join(stores, `ceiling-${crypto.randomUUID().slice(0, 8)}.db`), url);
    await device.open(true);
    const tried = async (size: Size, dry: boolean): Promise<string> => {
      try {
        await device.mutation(fill, { run: crypto.randomUUID(), ...size, dry });
        return "fits";
      } catch (error) {
        const text = String(error);
        if (dry && text.includes("fits")) return "fits";
        return /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
      }
    };
    const pushed = async (size: Size): Promise<string> => {
      const ran = await tried(size, false);
      if (ran !== "fits") return `device: ${ran}`;
      await device.idle();
      const settled = device.settled.findLast((held) => held.function === "ceilings:fill");
      return String(settled?.outcome ?? "unsettled");
    };

    const verdicts: Record<string, Verdicts> = {};
    for (const shape of SHAPES) {
      stage = `${shape.name} device`;
      let [low, high] = [shape.low, shape.high];
      if ((await tried(shape.at(low), true)) !== "fits") {
        failures.push(`${shape.name}: the device refused the smallest write`);
        continue;
      }
      if ((await tried(shape.at(high), true)) === "fits") {
        failures.push(`${shape.name}: the device ran the largest write, past every limit`);
        low = high;
      }
      while (high - low > 1) {
        const middle = Math.floor((low + high) / 2);
        const ran = await tried(shape.at(middle), true);
        if (ran === "fits") low = middle;
        else if (ran === "limit") high = middle;
        else {
          failures.push(`${shape.name}: a dry run threw ${ran}`);
          break;
        }
      }
      stage = `${shape.name} push`;
      const under = await pushed(shape.at(low - shape.page));
      const over = await tried(shape.at(low + shape.page), false);
      if (over !== "limit")
        failures.push(`${shape.name}: past the device's ceiling the device answered ${over}`);
      const held: Verdicts = { device: low, under, over };
      verdicts[shape.name] = held;
      if (under === "applied") continue;
      failures.push(
        `${shape.name}: the device ran ${low - shape.page}, which the deployment ${under}`,
      );
      stage = `${shape.name} deployment`;
      let [fits, past] = [shape.low, low];
      while (past - fits > 1) {
        const middle = Math.floor((fits + past) / 2);
        if ((await pushed(shape.at(middle))) === "applied") fits = middle;
        else past = middle;
      }
      held.deployment = fits;
    }
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "ceiling",
      phase: "once",
      ops: SHAPES.length,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
      stats: { verdicts },
    };
    for (const [name, held] of Object.entries(verdicts))
      console.log(`ceiling: ${name} ${JSON.stringify(held)}`);
    for (const failure of failures) console.error(`ceiling: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.ceiling.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
