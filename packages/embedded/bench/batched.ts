import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Batched } from "../../../docs/spec/fields/base.yaml";
import type { Join } from "../../../docs/spec/mutations/nested.yaml";

const seed = makeFunctionReference<"mutation">("kinds:seed");
const edit = makeFunctionReference<"mutation">("kinds:edit");
const get = makeFunctionReference<"query">("kinds:get");

const KINDS = ["text", "rich", "list", "map", "set", "count", "cell", "doc"];
const SIZES = [1, 12];

/**
 * The `batched` product check ({@link Batched}, {@link Join}): a push call of one offline edit and
 * of twelve, whose documents read per document written the runner holds not to grow (`Verdicts`).
 */
export class BatchedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "batched");
    verdict.watch();
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = `b${crypto.randomUUID().slice(0, 8)}`;
    const device = new Replica(join(stores, `batched-${run}.db`), url);
    await device.open(true);
    await hosted.mutation(seed, { run });
    stage = "hold";
    let stop = () => {};
    const held = await Promise.race([
      new Promise<unknown>((resolve) => {
        stop = device.watch(get, { run }, (row) => {
          if (record(row)) resolve(row);
        });
      }),
      new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
    ]);
    if (!record(held)) verdict.fail("the kinds row never reached the device");

    const phases: { edits: number; from: number; to: number }[] = [];
    let drawn = 0;
    for (const edits of SIZES) {
      stage = `${edits} edits`;
      await device.online(false);
      for (let at = 0; at < edits; at++) {
        const kind = KINDS[drawn % KINDS.length] ?? "count";
        drawn += 1;
        const params = [drawn * 7919, drawn * 104_729, drawn * 31, drawn * 17];
        await device.mutation(edit, { run, kind, params });
      }
      const from = Date.now() / 1000;
      await device.online(true);
      await Promise.race([
        device.idle(),
        new Promise<void>((resolve) =>
          setTimeout(() => {
            failures.push(`${edits} edits: the device was not idle within ${settleMs} ms`);
            resolve();
          }, settleMs),
        ),
      ]);
      phases.push({ edits, from, to: Date.now() / 1000 });
    }
    stop();
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);
    for (const failure of failures) console.error(`batched: ${failure}`);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "batched",
      phase: "once",
      ops: SIZES.reduce((sum, edits) => sum + edits, 0),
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
        devices: [{ device: 0, idle: failures.length === 0, valuesMatch: true }],
      },
      stats: { phases },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.batched.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
