import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Marks } from "./marks";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Swept } from "../../../docs/spec/fields/floor.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const seed = makeFunctionReference<"mutation">("papers:seed");
const stats = makeFunctionReference<"query">("sequencer:stats");
const kept = makeFunctionReference<"query">("sequencer:kept");

const SEEDED = 512;
/** A slice removes at least this many documents on average: below the line it may take thousands. */
const LEAST = 100;
const READ = 128;

interface Counted {
  readonly fields: number;
  readonly slices: number;
  readonly documents: number;
  readonly perThousand: number;
  readonly mostWritten: number;
  readonly mostRead: number;
  readonly mostMs: number;
  readonly passes: number;
}

/**
 * The `sweep` product check, {@link Swept}: hosted mutations insert `SEEDED` blocks of a paper and then
 * ten times as many, each block's text a collaborative field its floor pass moves and owes a sweep.
 * Once every field's floor moved and no sweep stands, the `sequencer:collect` slices since are
 * counted from the function log: each slice must remove at least `LEAST` documents on average, and
 * the slices per 1,000 documents removed at 10N stay within 1.5x of N's.
 *
 * The run is bounded by `EMBEDDED_BENCH_GUARD_MS`. It writes `PREFIX.backend.SCALE.sweep.json` and
 * exits 1 when red.
 */
export class SweepCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "sweep");
    let stage = "start";
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    if (out === undefined) verdict.fail("the sweep check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const rows: Row[] = [];
    const swept: Counted[] = [];

    for (const count of [SEEDED, 10 * SEEDED]) {
      stage = `seed ${count}`;
      const since = await marks.fence(hosted);
      const started = performance.now();
      const paper = String(await hosted.mutation(create, { run: `${run}:${count}` }));
      const fields: string[] = [];
      while (fields.length < count) {
        const texts = Array.from({ length: Math.min(SEEDED, count - fields.length) }, () => "b");
        const ids = (await hosted.mutation(seed, { paper, texts })) as string[];
        for (const id of ids) fields.push(Lineage.ref("paragraphs", id, "content"));
      }
      stage = `sweep ${count}`;
      for (let at = 0; at < fields.length;) {
        const batch = fields.slice(at, at + READ);
        const done = await Promise.all(
          batch.map(async (field) => {
            const shown = record(await hosted.query(stats, { field }));
            if (Number(shown?.floor ?? 0) < 1) return false;
            return !((await hosted.query(kept, { field })) as string[]).includes("sweeps");
          }),
        );
        const first = done.indexOf(false);
        if (first === -1) at += batch.length;
        else {
          at += first;
          await new Promise((resolve) => setTimeout(resolve, 200));
        }
      }
      const ended = performance.now();
      const fenced = await marks.fence(hosted);
      const ran = marks
        .lines(since)
        .filter((event) => Number(event.timestamp) < fenced && event.componentPath === "embedded");
      const slices = ran.filter((event) => event.identifier === "sequencer:collect");
      const usage = slices.map((event) => record(event.usageStats) ?? {});
      const documents = usage.reduce((sum, used) => sum + Number(used.databaseWriteDocuments), 0);
      const result: Counted = {
        fields: count,
        slices: slices.length,
        documents,
        perThousand: documents === 0 ? Infinity : (1000 * slices.length) / documents,
        mostWritten: Math.max(0, ...usage.map((used) => Number(used.databaseWriteDocuments))),
        mostRead: Math.max(0, ...usage.map((used) => Number(used.databaseReadDocuments))),
        mostMs: Math.max(0, ...slices.map((event) => 1000 * Number(event.executionTime ?? 0))),
        passes: ran.filter((event) => event.identifier === "sequencer:floor").length,
      };
      swept.push(result);
      console.log(`sweep: ${JSON.stringify(result)}`);
      if (result.perThousand > 1000 / LEAST)
        failures.push(
          `${count} fields: ${result.slices} slices removed ${documents} documents, ${result.perThousand.toFixed(1)} per 1,000, past ${1000 / LEAST}`,
        );
      rows.push({
        browser: "node",
        scale: count,
        subject: "embedded",
        workload: "sweep",
        phase: "once",
        ops: count,
        ms: ended - started,
        io: undefined,
        memory: { process: Footprint.read() },
      });
    }
    const [small, large] = swept;
    if (small !== undefined && large !== undefined && large.perThousand > 1.5 * small.perThousand)
      failures.push(
        `slices per 1,000 documents at 10N ${large.perThousand.toFixed(1)}, past 1.5x N's ${small.perThousand.toFixed(1)}`,
      );

    const report = {
      browser: "node",
      scale,
      rows,
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [],
      },
      sweep: swept,
    };
    for (const failure of failures) console.error(`sweep: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.sweep.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check sweep: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
