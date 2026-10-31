import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Replica } from "./linear/replica";
import { Hop } from "./reload";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Unpinned } from "../../../docs/spec/queries/pagination.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const drop = makeFunctionReference<"mutation">("watch:drop");
const paged = makeFunctionReference<"query">("watch:paged");

const LAG = 50;
const PAGE = 40;
const BODY = 120;
const FLIGHT = 2;

type Page = { page: { n: number }[]; isDone: boolean; continueCursor: string };
type Written = {
  write: string;
  pages: number;
  rows: number;
  expected: number;
  hosted: number;
  sizes: number[];
  first: number[];
};

/**
 * The `written` product check ({@link Unpinned}): a device's own insert or remove while page
 * `FLIGHT` of a paginated list is on the wire leaves every page loading to the deployment's end.
 */
export class WrittenCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "written");
    let stage = "seed";
    const guard = setTimeout(
      () => verdict.fail(`the written check stalled past its guard at ${stage}`),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const writes = ["insert", "remove"] as const;
    for (const write of writes)
      for (let from = 0; from < scale; from += 500)
        await hosted.mutation(seed, {
          run: `${run}:${write}`,
          count: Math.min(500, scale - from),
          bytes: BODY,
          from,
        });
    const hop = new Hop(new URL(url), LAG, LAG);
    const via = await hop.open();
    const device = new Replica(join(stores, `written-${run}.db`), via);
    await device.open(true);
    const failures: string[] = [];
    const results: Written[] = [];
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined) failures.push(`${what}: no answer within ${settleMs} ms`);
      return answer?.value;
    };
    for (const write of writes) {
      const list = `${run}:${write}`;
      const answers: Page[] = [];
      const latest: Page[] = [];
      let cursor: string | null = null;
      let written: Promise<unknown> | undefined;
      for (let k = 0; ; k += 1) {
        stage = `${write} page ${k}`;
        const args: Record<string, Value> = {
          run: list,
          paginationOpts: { numItems: PAGE, cursor },
        };
        device.watch<Page>(paged, args, (page) => (latest[k] = page));
        if (k === FLIGHT)
          written =
            write === "insert"
              ? device.mutation(seed, { run: list, count: 1, bytes: BODY, from: scale })
              : device.mutation(drop, { run: list, n: 1 });
        const answer = await bounded(
          stage,
          device.until<Page>(paged, args, (page) => page.page.length > 0 || page.isDone),
        );
        if (answer === undefined) break;
        answers.push(answer);
        if (answer.isDone) break;
        cursor = answer.continueCursor;
      }
      stage = `${write} write`;
      await bounded(stage, written ?? Promise.resolve());
      stage = `${write} idle`;
      await bounded(stage, device.idle());
      let rows = 0;
      let hostedCursor: string | null = null;
      for (;;) {
        const page = (await hosted.query(paged, {
          run: list,
          paginationOpts: { numItems: 500, cursor: hostedCursor },
        })) as Page;
        rows += page.page.length;
        if (page.isDone) break;
        hostedCursor = page.continueCursor;
      }
      const expected = write === "insert" ? scale + 1 : scale - 1;
      const held = new Set(latest.flatMap((answer) => answer.page.map((row) => row.n))).size;
      results.push({
        write,
        pages: latest.length,
        rows: held,
        expected,
        hosted: rows,
        sizes: latest.map((page) => page.page.length),
        first: answers.map((page) => page.page.length),
      });
      if (rows !== expected)
        failures.push(
          `${write}: the deployment holds ${rows} rows, not ${expected}: the write was lost`,
        );
      if (latest.some((page) => page.page.length > PAGE + 1))
        failures.push(
          `${write}: a page holds more than the ${PAGE} rows asked and the one written`,
        );
      if (held !== rows)
        failures.push(
          `${write}: the list stopped at ${latest.length} pages holding ${held} rows of the deployment's ${rows}`,
        );
    }
    await device.close();
    hop.close();
    clearTimeout(guard);
    const report = {
      browser: "node",
      rows: [],
      scale,
      lag: LAG,
      page: PAGE,
      results,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.written.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(`check written: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check written: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}
