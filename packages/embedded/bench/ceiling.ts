import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Predicted, Undercounted } from "../../../docs/spec/runtime/limits/transactions.yaml";

const fill = makeFunctionReference<"mutation">("ceilings:fill");
const saves = makeFunctionReference<"mutation">("ceilings:saves");
const seed = makeFunctionReference<"mutation">("nests:seed");
const got = makeFunctionReference<"query">("nests:get");

const NESTED = 160;
const SEEDED = 20;
const PAGE = 2;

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
 * The `nested` stage holds {@link Undercounted} for `ceilings:saves`: the most calls the device
 * runs over rows it wrote, against the most the replay applies over rows it never held.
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
    stage = "nested device";
    const [held, unheld] = ["held", "unheld"].map(
      (name) => `${name}-${crypto.randomUUID().slice(0, 8)}`,
    );
    for (let from = 0; from < NESTED; from += SEEDED)
      await device.mutation(seed, { run: held, from, count: SEEDED, body: "a" });
    const spends: Record<string, unknown>[] = [];
    let counted: unknown;
    const ran = async (
      run: string,
      calls: number,
      dry: boolean,
      checkpoints = true,
    ): Promise<string> => {
      try {
        await device.mutation(saves, { run, calls, checkpoints, dry });
        return "fits";
      } catch (error) {
        const text = String(error);
        const [, read, spent] = /fits (\d+) (\{[^}]*\})/.exec(text) ?? [];
        if (dry && read !== undefined) {
          if (Number(read) !== calls) return `read ${read}`;
          counted = JSON.parse(spent ?? "{}");
          return "fits";
        }
        return /Too many|limitExceeded/.test(text) ? "limit" : text.slice(0, 300);
      }
    };
    const replayed = async (run: string, calls: number): Promise<string> => {
      const outcome = await ran(run, calls, false);
      if (outcome !== "fits") return `device: ${outcome}`;
      await device.idle();
      const settled = device.settled.findLast((write) => write.function === "ceilings:saves");
      return String(settled?.outcome ?? "unsettled");
    };
    let [admitted, refused] = [0, NESTED];
    if ((await ran(held, NESTED, true)) === "fits") {
      failures.push(`nested: the device ran ${NESTED} calls, past every limit`);
      admitted = NESTED;
    }
    while (refused - admitted > 1) {
      const middle = Math.floor((admitted + refused) / 2);
      const outcome = await ran(held, middle, true);
      if (outcome === "fits") admitted = middle;
      else if (outcome === "limit") refused = middle;
      else {
        failures.push(`nested: a dry run of ${middle} calls threw ${outcome}`);
        break;
      }
    }
    const over = await ran(held, admitted + PAGE, true);
    const nested: Verdicts = { device: admitted, under: await replayed(held, admitted), over };
    verdicts.nested = nested;
    if (nested.under !== "applied")
      failures.push(
        `nested: the device ran ${admitted} calls, which the deployment ${nested.under}`,
      );
    if (nested.over !== "limit")
      failures.push(`nested: past the device's ceiling the device answered ${nested.over}`);
    stage = "nested spend";
    const hosted = new ConvexHttpClient(url);
    for (const checkpoints of [false, true])
      for (const calls of [4, 40]) {
        counted = undefined;
        const dry = await ran(held, calls, true, checkpoints);
        const predicted = counted;
        const pushed = await ran(held, calls, false, checkpoints);
        if (pushed === "fits") await device.idle();
        const first: { spent?: unknown } | null = await hosted.query(got, { run: held, n: 0 });
        spends.push({ calls, checkpoints, dry, predicted, pushed, replay: first?.spent });
      }
    stage = "nested deployment";
    for (let from = 0; from < NESTED; from += SEEDED)
      await hosted.mutation(seed, { run: unheld, from, count: SEEDED, body: "a" });
    const blind = await ran(unheld, NESTED, true);
    if (blind !== "read 0") failures.push(`nested: the device's run of unheld rows ${blind}`);
    let [applied, past] = [0, NESTED];
    if ((await replayed(unheld, NESTED)) === "applied") {
      failures.push(`nested: the deployment applied ${NESTED} calls, past every limit`);
      applied = NESTED;
    }
    while (past - applied > 1) {
      const middle = Math.floor((applied + past) / 2);
      if ((await replayed(unheld, middle)) === "applied") applied = middle;
      else past = middle;
    }
    nested.deployment = applied;
    if (admitted + PAGE <= applied)
      failures.push(
        `nested: the device refused ${admitted + PAGE} calls, which the deployment applies`,
      );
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
      stats: { verdicts, spends },
    };
    for (const [name, held] of Object.entries(verdicts))
      console.log(`ceiling: ${name} ${JSON.stringify(held)}`);
    for (const spend of spends) console.log(`ceiling: nested spend ${JSON.stringify(spend)}`);
    for (const failure of failures) console.error(`ceiling: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.ceiling.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
