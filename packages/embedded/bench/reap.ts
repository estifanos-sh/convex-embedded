import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { LIMITS } from "../src/lib/limits";
import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Slices, Waits } from "../../../docs/spec/fields/detached.yaml";
import type { Window } from "../../../docs/spec/fields/sequencer.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const seed = makeFunctionReference<"mutation">("papers:seed");
const insert = makeFunctionReference<"mutation">("papers:insert");
const fleeting = makeFunctionReference<"mutation">("papers:fleeting");
const type = makeFunctionReference<"mutation">("papers:type");
const bold = makeFunctionReference<"mutation">("papers:bold");
const clear = makeFunctionReference<"mutation">("papers:clear");
const page = makeFunctionReference<"query">("papers:page");
const kept = makeFunctionReference<"query">("sequencer:kept");
const stats = makeFunctionReference<"query">("sequencer:stats");
const lineages = makeFunctionReference<"query">("sequencer:lineages");
const hold = makeFunctionReference<"mutation">("scheduler:hold");
const holding = makeFunctionReference<"query">("scheduler:holding");
const release = makeFunctionReference<"mutation">("scheduler:release");

const BLOCKS = 20;
const TYPED = 128;
/** What one read of a range takes past `Meter.STEP`, each document as large as one may be. */
const TAKE = Math.floor((LIMITS.bytesRead - 4 * LIMITS.documentBytes) / (2 * LIMITS.documentBytes));
const RANGES = 16;
const FIELDS = ["content", "children"];
/** Fields whose records queue at once: past what one listing of the queues reads (review112). */
const DEVICES = 27;
const RECORD = 40;
const QUEUED = DEVICES * RECORD * FIELDS.length;
const HOLDS = 8;

type Page = { page: { _id: string }[]; isDone: boolean; continueCursor: string };

interface Counted {
  readonly fields: number;
  readonly runs: number;
  readonly retried: number;
  readonly empty: number;
  readonly written: number;
  readonly perField: number;
  readonly perRun: number;
  readonly mostWritten: number;
  readonly mostRead: number;
  readonly ms: number;
}

/** The `reap` product check (`bench/SPEC.md`; {@link Waits}, {@link Slices}, {@link Window}). */
export class ReapCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "reap");
    let stage = "start";
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    if (out === undefined) verdict.fail("the reap check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const rows: Row[] = [];
    const counted: Record<string, unknown> = {};
    const device = new Replica(join(stores, `reap-${run}`, "store.db"), url);
    await device.open(true);
    const started = performance.now();

    const gone = async (fields: readonly string[]): Promise<string[]> => {
      const deadline = performance.now() + settleMs;
      for (;;) {
        const left = (
          await Promise.all(
            fields.map(async (field) =>
              ((await hosted.query(kept, { field })) as string[]).map(
                (table) => `${field}:${table}`,
              ),
            ),
          )
        ).flat();
        if (left.length === 0 || performance.now() > deadline) return left;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
    };
    const count = (name: string, fields: number, since: number, fenced: number): Counted => {
      const attempts = marks
        .lines(since)
        .filter(
          (event) =>
            Number(event.timestamp) < fenced &&
            event.componentPath === "embedded" &&
            event.identifier === "jobs:reap",
        );
      const runs = attempts.filter((event) => event.willRetry !== true);
      const usage = runs.map((event) => record(event.usageStats) ?? {});
      const writes = usage.map((used) => Number(used.databaseWriteDocuments));
      const written = writes.reduce((sum, each) => sum + each, 0);
      const result: Counted = {
        fields,
        runs: runs.length,
        retried: attempts.length - runs.length,
        empty: writes.filter((each) => each <= 1).length,
        written,
        perField: runs.length / fields,
        perRun: runs.length === 0 ? 0 : written / runs.length,
        mostWritten: Math.max(0, ...writes),
        mostRead: Math.max(0, ...usage.map((used) => Number(used.databaseReadDocuments))),
        ms: attempts.reduce((sum, event) => sum + 1000 * Number(event.executionTime ?? 0), 0),
      };
      counted[name] = result;
      console.log(`reap: ${name} ${JSON.stringify(result)}`);
      if (result.empty > 0)
        failures.push(`${name}: ${result.empty} of ${result.runs} reap runs deleted nothing`);
      if (name.startsWith("held-") && result.retried > 0)
        failures.push(`${name}: ${result.retried} reap attempts retried against another pass`);
      return result;
    };

    const held: Counted[] = [];
    for (const blocks of [BLOCKS, 10 * BLOCKS]) {
      stage = `held ${blocks}`;
      const paper = String(await hosted.mutation(create, { run: `${run}:${blocks}` }));
      const window = { paper, paginationOpts: { numItems: blocks + 1, cursor: null } };
      await device.until<{ page: unknown[] }>(page, window, () => true);
      let after: string | null = null;
      for (let at = 0; at < blocks; at++)
        after = String(await device.mutation(insert, { paper, after, text: `b${at}` }));
      await device.idle();
      const shown = await device.until<{ page: { _id: string }[] }>(
        page,
        window,
        (answer) => answer.page.length === blocks,
      );
      const lineage = (await hosted.query(lineages, {
        rows: shown.page.map(({ _id }) => ({ table: "paragraphs", id: _id })),
      })) as string[];
      const fields = lineage.flatMap((id) =>
        FIELDS.map((field) => Lineage.ref("paragraphs", id, field)),
      );
      const since = await marks.fence(hosted);
      const begun = performance.now();
      await device.mutation(clear, { paper, take: blocks });
      await device.idle();
      const left = await gone(fields);
      if (left.length > 0)
        failures.push(
          `held ${blocks}: ${left.length} tables still hold a field: ${left.slice(0, 4).join(", ")}`,
        );
      const ended = performance.now();
      held.push(count(`held-${blocks}`, fields.length, since, await marks.fence(hosted)));
      rows.push(ReapCheck.#row(scale, `held-${blocks}`, fields.length, ended - begun));
    }
    const [small, large] = held;
    if (small !== undefined && large !== undefined) {
      if (large.perField > 1.5 * small.perField)
        failures.push(
          `held: runs per field at 10N ${large.perField.toFixed(2)}, past 1.5x N's ${small.perField.toFixed(2)}`,
        );
      if (1.5 * large.perRun < small.perRun)
        failures.push(
          `held: documents per run at 10N ${large.perRun.toFixed(2)}, below N's ${small.perRun.toFixed(2)} over 1.5`,
        );
    }

    stage = "deep";
    const paper = String(await hosted.mutation(create, { run: `${run}:deep` }));
    const [id] = (await hosted.mutation(seed, { paper, texts: [""] })) as string[];
    if (id === undefined) verdict.fail("deep: the seed made no block");
    let text = "k";
    await hosted.mutation(type, { id, text, base: "" });
    let unhold = () => {};
    await new Promise<void>((resolve) => {
      unhold = device.watch<{ page: unknown[] }>(
        page,
        { paper, paginationOpts: { numItems: 2, cursor: null } },
        (answer) => {
          if (answer.page.length === 1) resolve();
        },
      );
    });
    await device.idle();
    const watcher = new ConvexClient(url);
    let unwatch = () => {};
    await new Promise<void>((resolve) => {
      unwatch = watcher.onUpdate(
        stats,
        { field: Lineage.ref("paragraphs", id, "content") },
        (answer: { pin: number | null } | null) => {
          if (answer !== null && answer.pin !== null) resolve();
        },
      );
    });
    unwatch();
    await watcher.close();
    await device.online(false);
    for (let at = 0; at < TYPED; at++) {
      const next = `${text}k`;
      await hosted.mutation(type, { id, text: next, base: text });
      text = next;
    }
    const fields = FIELDS.map((field) => Lineage.ref("paragraphs", id, field));
    const before = await Promise.all(
      fields.map(async (field) => (await hosted.query(kept, { field })) as string[]),
    );
    console.log(`reap: deep holds ${JSON.stringify(before)}`);
    const since = await marks.fence(hosted);
    const begun = performance.now();
    await hosted.mutation(clear, { paper, take: 1 });
    await device.online(true);
    const left = await gone(fields);
    if (left.length > 0)
      failures.push(`deep: ${left.length} tables still hold the field: ${left.join(", ")}`);
    const ended = performance.now();
    const deep = count("deep", fields.length, since, await marks.fence(hosted));
    unhold();
    if (deep.mostWritten <= RANGES * TAKE)
      failures.push(
        `deep: the largest reap run wrote ${deep.mostWritten} documents, no range past one read's ${TAKE}`,
      );
    rows.push(ReapCheck.#row(scale, "deep", fields.length, ended - begun));

    stage = "fleeting";
    const fleeted = String(await hosted.mutation(create, { run: `${run}:fleeting` }));
    const ids = [
      String(await hosted.mutation(fleeting, { paper: fleeted, text: "h" })),
      String(await device.mutation(fleeting, { paper: fleeted, text: "d" })),
    ];
    await device.idle();
    const fleet = ids.flatMap((id) => FIELDS.map((field) => Lineage.ref("paragraphs", id, field)));
    const stayed = await gone(fleet);
    if (stayed.length > 0)
      failures.push(`fleeting: ${stayed.length} tables still hold a field: ${stayed.join(", ")}`);

    stage = "queue";
    const devices = await Promise.all(
      Array.from({ length: DEVICES }, async (_, at) => {
        const each = new Replica(join(stores, `reap-${run}`, `queue-${at}.db`), url);
        await each.open(true);
        const paper = String(await hosted.mutation(create, { run: `${run}:queue:${at}` }));
        const texts = Array.from({ length: RECORD }, () => "q");
        await hosted.mutation(seed, { paper, texts });
        const window = { paper, paginationOpts: { numItems: texts.length + 1, cursor: null } };
        let stop = () => {};
        const answer = await new Promise<Page>((resolve) => {
          stop = each.watch<Page>(page, window, (shown) => {
            if (shown.page.length === texts.length) resolve(shown);
          });
        });
        await each.idle();
        return { device: each, stop, blocks: answer.page.map(({ _id }) => _id) };
      }),
    );
    await hosted.mutation(hold, { count: HOLDS });
    while (((await hosted.query(holding, {})) as number) < HOLDS)
      await new Promise((resolve) => setTimeout(resolve, 50));
    const held0 = await marks.fence(hosted);
    await Promise.all(
      devices.map(async ({ device: each, blocks }) => {
        await each.mutation(bold, { ids: blocks });
      }),
    );
    let pushed = -1;
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 2000));
      const now = marks.lines(held0).filter((event) => event.identifier === "embedded:push").length;
      if (now === pushed) break;
      pushed = now;
    }
    await hosted.mutation(release, {});
    const releasing = performance.now();
    await Promise.all(devices.map(({ device: each }) => each.idle()));
    const placing = performance.now() - releasing;
    const after = marks.lines(held0).filter((event) => event.componentPath === "embedded");
    const usage = (name: string) =>
      after
        .filter((event) => event.identifier === name)
        .map((event) => ({
          error: typeof event.error === "string" ? event.error.slice(0, 120) : undefined,
          read: Number(record(event.usageStats)?.databaseReadDocuments ?? 0),
          returned: Number(event.returnBytes ?? 0),
        }));
    const rejected = after.filter((event) => event.identifier === "sequencer:reject").length;
    counted.queue = {
      fields: QUEUED,
      pushes: pushed,
      placing,
      wakes: usage("jobs:wake"),
      queued: usage("jobs:queued").filter((each) => each.error !== undefined || each.read > 1000),
      sequenced: after.filter((event) => event.identifier === "sequencer:sequence").length,
      rejected,
    };
    console.log(`reap: queue ${JSON.stringify(counted.queue)}`);
    if (rejected > 0) failures.push(`queue: ${rejected} records refused for no fault of their own`);
    for (const { stop } of devices) stop();
    await Promise.all(devices.map(({ device: each }) => each.destroy()));
    await device.destroy();

    const report = {
      browser: "node",
      scale,
      rows,
      timed: [
        (performance.timeOrigin + started) / 1000,
        (performance.timeOrigin + performance.now()) / 1000,
      ],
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
      reap: counted,
    };
    for (const failure of failures) console.error(`reap: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.reap.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check reap: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  static #row(scale: number, phase: string, ops: number, ms: number): Row {
    return {
      browser: "node",
      scale,
      subject: "embedded",
      workload: `reap-${phase}`,
      phase: "once",
      ops,
      ms,
      io: undefined,
      memory: { process: Footprint.read() },
    };
  }
}
