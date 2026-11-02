import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { WARNING } from "../src/component/meter";
import { Slice } from "../src/component/slice";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { FOREIGN } from "./linear/tamper";
import { Marks } from "./marks";
import { ResetCheck } from "./reset";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Kept as KeptLaw, Slices, Work } from "../../../docs/spec/sync/reset.md";

const create = makeFunctionReference<"mutation">("papers:create");
const seed = makeFunctionReference<"mutation">("papers:seed");
const order = makeFunctionReference<"mutation">("papers:order");
const bold = makeFunctionReference<"mutation">("papers:bold");
const outline = makeFunctionReference<"query">("papers:outline");
const titles = makeFunctionReference<"mutation">("titles:seedMany");
const reset = makeFunctionReference<"mutation">("sequencer:reset");
const clearPaper = makeFunctionReference<"mutation">("papers:clear");
const clearTitles = makeFunctionReference<"mutation">("titles:clear");

const CHUNK = 100;
/** The ratio of a per-block or per-slice cost at 10N over N past which the reset is not linear. */
const LINEAR = 1.5;
const LINE = (Slice.TIME * WARNING) / 1000;
const WORDS = "the quick brown fox jumps over a lazy dog while notes sync offline and merge later";

type Sliced = Awaited<ReturnType<typeof ResetCheck.slices>>;

interface Measured {
  readonly blocks: number;
  readonly fields: number;
  readonly slices: number;
  readonly failed: number;
  readonly documentsRead: number;
  readonly documentsWritten: number;
  readonly bytesRead: number;
  readonly bytesWritten: number;
  readonly bytesKept: number;
  readonly readPerKept: number;
  readonly perSlice: { documents: number; ms: number; userMs: number; work: number };
  readonly most: { documents: number; ms: number; userMs: number; work: number };
  readonly perBlock: { slices: number; documents: number; ms: number };
  readonly fit: { least: number; most: number };
  readonly steps: Record<string, { count: number; work: number }>;
}

/**
 * The `restore` scale gate ({@link Slices}, {@link Work}): a paper of `scale` blocks, as the notes
 * demo's note, every third bold, beside as many searched titles, then the same at `10 × scale`;
 * after each, the component's stamp names another wire contract and a reset runs to the end. Each reset's slices, documents and
 * milliseconds per slice and per block, and its bytes read per byte kept, are reported: none fails,
 * and each of them at 10N stays within {@link LINEAR} of N's. Then the app deletes the larger paper's rows
 * and a reset runs while their collection is pending: it restores only the rows that stand
 * ({@link KeptLaw}).
 */
export class RestoreCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "restore");
    verdict.watch();
    let phase = "seed";
    const guard = setTimeout(
      () => verdict.fail(`the restore check stalled past its guard at ${phase}`),
      guardMs,
    );
    if (out === undefined)
      verdict.fail("the restore check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    await ResetCheck.fresh();
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const measured: Measured[] = [];
    let fields = 0;
    const resetting = async (what: string): Promise<void> => {
      await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
      let revived = 0;
      const ended = ResetCheck.current(live, async () => {
        revived += 1;
        if (revived > 3)
          verdict.fail(`the reset of ${what} stalled ${revived} times: no slice fits`);
        return await hosted.mutation(reset, { declared: ResetCheck.declared() });
      });
      await hosted.mutation(reset, { declared: ResetCheck.declared() });
      await ended;
    };
    const papers: string[] = [];
    for (const blocks of [scale, 10 * scale]) {
      phase = `seed ${blocks}`;
      const paper = await hosted.mutation(create, { run: `${run}:${blocks}` });
      papers.push(paper);
      for (let from = 0; from < blocks; from += CHUNK) {
        const texts = Array.from(
          { length: Math.min(CHUNK, blocks - from) },
          (_, at) => `${from + at}: ${WORDS}`,
        );
        const ids: string[] = await hosted.mutation(seed, { paper, texts });
        await hosted.mutation(order, { paper, ids });
        await hosted.mutation(bold, { ids: ids.filter((_, at) => (from + at) % 3 === 0) });
        await hosted.mutation(titles, {
          run: `${run}:${blocks}`,
          n: texts.length,
          title: `Row ${from}: ${WORDS}`,
          from,
        });
      }
      const held: string[] = await hosted.query(outline, { paper });
      if (held.length !== blocks) failures.push(`the paper of ${blocks} holds ${held.length}`);
      fields += 3 * blocks + 1;

      phase = `reset ${blocks}`;
      const since = Date.now() / 1000;
      await resetting(`${blocks} blocks`);
      const slices = await ResetCheck.slices(marks, since, hosted);
      const after: string[] = await hosted.query(outline, { paper });
      if (after.length !== blocks)
        failures.push(`the paper of ${blocks} holds ${after.length} blocks after its reset`);
      measured.push(RestoreCheck.measure(blocks, fields, slices));
    }
    const [small, large] = measured;
    if (small === undefined || large === undefined)
      verdict.fail("the restore check measured no reset");

    phase = "gone";
    const goneSince = Date.now() / 1000;
    const deleted = 3 * large.blocks + 1;
    await RestoreCheck.clear(hosted, papers[1] ?? "", `${run}:${large.blocks}`);
    await resetting("deleted blocks");
    const goneSlices = await ResetCheck.slices(marks, goneSince, hosted);
    const gone = {
      ...RestoreCheck.counted(goneSlices),
      reaps: ResetCheck.ran(marks, goneSince, "sequencer:reap"),
      collects: ResetCheck.ran(marks, goneSince, "sequencer:collect"),
    };
    const left: string[] = await hosted.query(outline, { paper: papers[0] ?? "" });
    if (left.length !== small.blocks)
      failures.push(`the paper of ${small.blocks} holds ${left.length} blocks after the reset`);
    const restored = RestoreCheck.counted(large.steps).restored;
    if (gone.restored !== restored - deleted)
      failures.push(
        `the reset after ${deleted} fields' rows were deleted restored ${gone.restored} values, not the ${restored - deleted} of the rows that stand`,
      );
    clearTimeout(guard);
    await live.close();
    for (const at of measured)
      if (at.failed > 0)
        failures.push(`the reset of ${at.blocks} blocks failed ${at.failed} slices`);
    for (const at of measured)
      if (at.most.userMs > LINE)
        failures.push(
          `a slice of the reset of ${at.blocks} blocks ran ${at.most.userMs} ms, past ${LINE} ms`,
        );
    const ratios = {
      slicesPerBlock: large.perBlock.slices / small.perBlock.slices,
      documentsPerBlock: large.perBlock.documents / small.perBlock.documents,
      documentsPerSlice: large.perSlice.documents / small.perSlice.documents,
      readPerKept: large.readPerKept / small.readPerKept,
      userMsPerSlice: large.perSlice.userMs / small.perSlice.userMs,
    };
    const walls = {
      msPerBlock: large.perBlock.ms / small.perBlock.ms,
      msPerSlice: large.perSlice.ms / small.perSlice.ms,
    };
    for (const [name, ratio] of Object.entries(ratios))
      if (ratio > LINEAR)
        failures.push(`${name} at 10N is ${ratio.toFixed(2)}x N's, past ${LINEAR}x: not linear`);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "restore",
      phase: "once",
      ops: large.slices,
      ms: 0,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      resets: measured,
      gone: { deleted, ...gone },
      ratios,
      walls,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check restore: ${JSON.stringify({ ...report, rows: undefined })}`);
    for (const failure of failures) console.error(`check restore: ${failure}`);
    const path = `${out}.backend.${scale}.restore.json`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  static async clear(hosted: ConvexHttpClient, paper: string, run: string): Promise<void> {
    for (let done = false; !done;) done = await hosted.mutation(clearPaper, { paper, take: CHUNK });
    for (let done = false; !done;) done = await hosted.mutation(clearTitles, { run, take: CHUNK });
  }

  static counted(
    this: void,
    steps: Sliced | Measured["steps"],
  ): { slices: number; restored: number; kept: number; detached: number } {
    const tally: Record<string, number> = {};
    const add = (step: string, count: number) => {
      tally[step] = (tally[step] ?? 0) + count;
    };
    if (Array.isArray(steps))
      for (const step of steps.flatMap((slice) => slice.steps)) add(step.step, step.count);
    else for (const [step, { count }] of Object.entries(steps)) add(step, count);
    return {
      slices: Array.isArray(steps) ? steps.length : 0,
      restored: tally.drop ?? 0,
      kept: tally.keep ?? 0,
      detached: tally.detached ?? 0,
    };
  }

  static measure(this: void, blocks: number, fields: number, slices: Sliced): Measured {
    const sum = (of: (slice: Sliced[number]) => number) =>
      slices.reduce((total, slice) => total + of(slice), 0);
    const most = (of: (slice: Sliced[number]) => number) => Math.max(0, ...slices.map(of));
    const documents = (slice: Sliced[number]) => slice.documentsRead + slice.documentsWritten;
    const work = (slice: Sliced[number]) =>
      slice.steps.reduce((total, step) => total + step.work, 0) / 1000;
    const count = Math.max(1, slices.length);
    const bytesRead = sum((slice) => slice.bytesRead);
    const bytesKept = sum((slice) =>
      slice.steps.reduce(
        (kept, step) => kept + (step.step === "keep" ? step.spent.bytesWritten : 0),
        0,
      ),
    );
    const fits = slices
      .filter((slice) => work(slice) > 0)
      .map((slice) => slice.userMs / work(slice));
    const steps: Record<string, { count: number; work: number }> = {};
    for (const step of slices.flatMap((slice) => slice.steps)) {
      const held = steps[step.step] ?? { count: 0, work: 0 };
      held.count += step.count;
      held.work += step.work;
      steps[step.step] = held;
    }
    return {
      blocks,
      fields,
      slices: slices.length,
      failed: slices.filter((slice) => slice.failed).length,
      documentsRead: sum((slice) => slice.documentsRead),
      documentsWritten: sum((slice) => slice.documentsWritten),
      bytesRead,
      bytesWritten: sum((slice) => slice.bytesWritten),
      bytesKept,
      readPerKept: bytesRead / Math.max(1, bytesKept),
      perSlice: {
        documents: sum(documents) / count,
        ms: sum((slice) => slice.ms) / count,
        userMs: sum((slice) => slice.userMs) / count,
        work: sum(work) / count,
      },
      most: {
        documents: most(documents),
        ms: most((slice) => slice.ms),
        userMs: most((slice) => slice.userMs),
        work: most(work),
      },
      perBlock: {
        slices: slices.length / fields,
        documents: sum(documents) / fields,
        ms: sum((slice) => slice.ms) / fields,
      },
      fit: { least: Math.min(...fits), most: Math.max(...fits) },
      steps,
    };
  }
}
