import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record, text } from "../src/lib/record";
import { Transport } from "../src/server/transport";
import { InsertsCheck } from "./inserts";
import { Calls } from "./linear/convex/calls";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import { Stopper } from "./stopper";
import type { Control, Hold, Listed } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("kinds:seed");
const grow = makeFunctionReference<"mutation">("kinds:grow");
const get = makeFunctionReference<"query">("kinds:get");
const partsSeed = makeFunctionReference<"mutation">("parts:seed");
const rewrite = makeFunctionReference<"mutation">("parts:rewrite");
const partsGet = makeFunctionReference<"query">("parts:get");
const plainCreate = makeFunctionReference<"mutation">("plain:create");
const plainEdit = makeFunctionReference<"mutation">("plain:edit");

const RECORDS = 8;
const ROWS = 30;
const LINEAR = 1.5;
const REWRITES = 7;
const ITEMS = { count: 12, width: 8000 };

/** A committed `embedded:push`: the records its runs replayed and the documents it read. */
interface Pushed {
  readonly records: number;
  readonly read: number;
}

interface Measured {
  readonly records: number;
  readonly rows: number;
  readonly ms: number;
  readonly pushes: number;
  readonly committed: readonly Pushed[];
  readonly lost: number;
  readonly read: number;
  readonly written: number;
  readonly pushMs: number;
  readonly calls: Awaited<ReturnType<typeof InsertsCheck.calls>>;
  readonly outcomes: Record<string, number>;
}

/** `bench/SPEC.md`, `behind` and `behind-limit`: {@link Listed}, {@link Hold}. */
export class BehindCheck {
  constructor(
    private readonly setting: Venue,
    private readonly limit = false,
  ) {}

  async run(): Promise<void> {
    await (this.limit ? this.#limit() : this.#costs());
  }

  /**
   * {@link Hold}: the run's last rewrite renders in the deployment's row. A fold that finds nothing
   * leaves its job named in the control ({@link Control}), so the rendered row is the event.
   */
  static async #rendered(
    client: ConvexClient,
    run: string,
    fill: number,
    seen: (shows: string) => void,
  ): Promise<void> {
    await new Promise<void>((shown) => {
      new Stopper().watch((stop) =>
        client.onUpdate(partsGet, { run }, (row) => {
          const items = record(record(row)?.doc)?.items;
          const numbers = Array.isArray(items) ? record(items[0])?.n : undefined;
          const first = Array.isArray(numbers) ? numbers[0] : undefined;
          seen(
            `${Array.isArray(items) ? items.length : "no"} items, the first from ${String(first)}`,
          );
          if (!Array.isArray(items) || items.length !== ITEMS.count || first !== fill) return;
          stop();
          shown();
        }),
      );
    });
  }

  /**
   * Each `embedded:push` the log holds from `since`: those that committed, and how many attempts
   * did not. An attempt that lost its optimistic concurrency race to a settle carries `occInfo`
   * and Convex runs it again whole, and one that failed its device sends again, so neither is a
   * read its records' push makes (the `grown` gate counts the same pushes, `runner/functions.ts`).
   * A record's replay is one run line naming the bench module's transport.
   */
  static #pushes(this: void, marks: Marks, since: number): { committed: Pushed[]; lost: number } {
    const committed: Pushed[] = [];
    let lost = 0;
    const run = `'${Calls.RUN}'`;
    const transport = `'${Transport.MODULE}/kinds:`;
    for (const event of marks.lines(since)) {
      if (event.identifier !== "embedded:push") continue;
      if (Boolean(event.occInfo) || Boolean(event.error)) {
        lost += 1;
        continue;
      }
      const lines = Array.isArray(event.logLines) ? event.logLines : [];
      const records = lines.filter((line) => {
        const messages: unknown = record(line)?.messages;
        if (!Array.isArray(messages)) return false;
        const [mark, kind, target] = messages.map((message) => text(message) ?? "");
        return mark === run && kind === "'mutation'" && target?.startsWith(transport) === true;
      }).length;
      const usage = record(event.usageStats) ?? {};
      committed.push({ records, read: Number(usage.databaseReadDocuments ?? 0) });
    }
    return { committed, lost };
  }

  /** The documents each further record of a committed push reads, and its call's own: the least
   * squares line of each push's documents over its records. */
  static #line(
    this: void,
    pushes: readonly Pushed[],
  ): { each: number; fixed: number; fitted: boolean } {
    const mean = (of: (pushed: Pushed) => number): number =>
      pushes.reduce((sum, pushed) => sum + of(pushed), 0) / pushes.length;
    const [records, read] = [mean((pushed) => pushed.records), mean((pushed) => pushed.read)];
    const spread = mean((pushed) => (pushed.records - records) ** 2);
    if (!(spread > 0)) return { each: records > 0 ? read / records : 0, fixed: 0, fitted: false };
    const each = mean((pushed) => (pushed.records - records) * (pushed.read - read)) / spread;
    return { each, fixed: read - each * records, fitted: true };
  }

  static #items(this: void, row: unknown): unknown[] {
    const nested = record(record(row)?.nested);
    return Array.isArray(nested?.list) ? nested.list : [];
  }

  /**
   * {@link Hold}: the run's row shows `count` items. A fold that finds nothing leaves its job named
   * in the control, so the control never shows a field folded through ({@link Control}); the
   * row the deployment renders does.
   */
  static async #shows(client: ConvexClient, run: string, count: number): Promise<void> {
    await new Promise<void>((shown) => {
      new Stopper().watch((stop) =>
        client.onUpdate(get, { run }, (row) => {
          if (BehindCheck.#items(row).length !== count) return;
          stop();
          shown();
        }),
      );
    });
  }

  async #limit(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "behind-limit");
    verdict.watch();
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const client = new ConvexClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const cases: Record<string, unknown>[] = [];
    stage = "hold";
    await hosted.mutation(partsSeed, { run });
    const behind = new Replica(join(stores, `limit-${run}-a.db`), url);
    const writer = new Replica(join(stores, `limit-${run}-b.db`), url);
    await behind.open(true);
    await writer.open(true);
    await behind.hold(partsGet, { run }, Boolean);
    await writer.hold(partsGet, { run }, Boolean);
    await behind.online(false);
    await behind.mutation(rewrite, { run, count: 1, width: 1, fill: 1 });
    await behind.mutation(rewrite, { run, count: 1, width: 1, fill: 2 });
    stage = "the log: the writer's small rewrite settles";
    await writer.mutation(rewrite, { run, count: 1, width: 1, fill: 3 });
    await writer.idle();
    for (let at = 0; at < REWRITES; at += 1) {
      stage = `the log: the writer's rewrite ${String(at)} of ${String(REWRITES)} settles`;
      await writer.mutation(rewrite, { run, ...ITEMS, fill: at });
      await writer.idle();
    }
    const wedged = writer.settled.filter((settled) => settled.outcome !== "applied").length;
    // A refused rewrite never renders: its settlement ends the wait the row's answer would.
    if (wedged > 0) failures.push(`the writer's rewrites settled ${String(wedged)} not applied`);
    else {
      const waiting = `the log: the deployment's row shows the last rewrite, the first item from ${String(REWRITES - 1)}`;
      stage = `${waiting}; no answer yet`;
      await BehindCheck.#rendered(client, run, REWRITES - 1, (shows) => {
        stage = `${waiting}; it shows ${shows}`;
      });
    }
    stage = "return";
    const started = performance.now();
    await behind.online(true);
    await behind.idle();
    const outcomes: Record<string, number> = {};
    for (const settled of behind.settled) {
      const key = `${String(settled.outcome)} ${String(settled.code ?? "")} ${String(settled.refusal ?? "")} ${String(settled.cause ?? "").slice(0, 140)}`;
      outcomes[key] = (outcomes[key] ?? 0) + 1;
    }
    cases.push({ ms: performance.now() - started, outcomes, wedged });
    console.log(`check behind-limit: wedged ${String(wedged)}: ${JSON.stringify(outcomes)}`);
    for (const outcome of Object.keys(outcomes))
      if (!outcome.startsWith("applied") && !outcome.includes("limitExceeded"))
        failures.push(`settled ${outcome}`);
    await behind.destroy();
    await writer.destroy();
    clearTimeout(guard);
    await client.close();
    const row: Row = {
      browser: "node",
      scale,
      workload: "behind-limit",
      ops: cases.length,
    };
    for (const failure of failures) console.error(`check behind-limit: ${failure}`);
    const written = `${out}.backend.${scale}.behind-limit.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(
      written,
      JSON.stringify(
        { browser: "node", rows: [row], cases, check: { pass: failures.length === 0, failures } },
        null,
        2,
      ),
    );
    process.exit(failures.length === 0 ? 0 : 1);
  }

  async #costs(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "behind");
    verdict.watch();
    let stage = "open";
    let devices: Replica[] = [];
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the check stalled past its guard at ${stage}: ${devices.map((device) => JSON.stringify(device.state()).slice(0, 2000)).join(" ")}`,
        ),
      guardMs,
    );
    if (out === undefined)
      verdict.fail("the behind check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const client = new ConvexClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const measured: Measured[] = [];
    const list = BehindCheck.#items;

    for (const records of [RECORDS, 10 * RECORDS])
      for (const rows of [ROWS, 10 * ROWS]) {
        const tag = `${run}:${records}:${rows}`;
        stage = `${tag}: hold`;
        await hosted.mutation(seed, { run: tag });
        const behind = new Replica(join(stores, `behind-${run}`, `${records}-${rows}-a.db`), url);
        const writer = new Replica(join(stores, `behind-${run}`, `${records}-${rows}-b.db`), url);
        devices = [behind, writer];
        await behind.open(true);
        await writer.open(true);
        await behind.hold(get, { run: tag }, Boolean);
        await writer.hold(get, { run: tag }, Boolean);
        await behind.online(false);
        stage = `${tag}: offline`;
        for (let at = 0; at < records; at += 1) await behind.mutation(grow, { run: tag, count: 1 });
        await writer.online(false);
        for (let at = 0; at < rows; at += 1) await writer.mutation(grow, { run: tag, count: 1 });
        stage = `${tag}: the seed, the writer's push`;
        await writer.online(true);
        await writer.idle();
        stage = `${tag}: the seed, the deployment renders ${rows} items`;
        await BehindCheck.#shows(client, tag, rows);
        stage = `${tag}: return`;
        const since = await marks.fence(hosted);
        const settledFrom = behind.settled.length;
        const started = performance.now();
        await behind.online(true);
        await behind.idle();
        const ms = performance.now() - started;
        stage = `${tag}: the deployment renders ${records + rows} items`;
        await BehindCheck.#shows(client, tag, records + rows);
        const calls = await InsertsCheck.calls(marks, since, hosted);
        const pushed = calls["/embedded:push"] ?? { count: 0, read: 0, written: 0, ms: 0 };
        const { committed, lost } = BehindCheck.#pushes(marks, since);
        const held = list(await hosted.query(get, { run: tag }));
        stage = `${tag}: the device shows them`;
        const kept = list(
          await behind.until(get, { run: tag }, (row) => list(row).length === records + rows),
        );
        if (JSON.stringify(kept) !== JSON.stringify(held))
          failures.push(`${stage}: the device's list is not the deployment's`);
        const outcomes: Record<string, number> = {};
        for (const settled of behind.settled.slice(settledFrom)) {
          const key = `${String(settled.outcome)}${settled.code === undefined ? "" : ` ${String(settled.code)}`}`;
          outcomes[key] = (outcomes[key] ?? 0) + 1;
        }
        for (const [outcome, count] of Object.entries(outcomes))
          if (!outcome.startsWith("applied"))
            failures.push(`${stage}: ${count} records settled ${outcome}`);
        measured.push({
          records,
          rows,
          ms,
          pushes: pushed.count,
          committed,
          lost,
          read: pushed.read,
          written: pushed.written,
          pushMs: pushed.ms,
          calls,
          outcomes,
        });
        await behind.destroy();
        await writer.destroy();
      }
    stage = "the plain control";
    const since = await marks.fence(hosted);
    const paper = String(await hosted.mutation(plainCreate, { run }));
    const plainFrom = performance.now();
    for (let at = 0; at < 10 * RECORDS; at += 1)
      await hosted.mutation(plainEdit, { paper, run: `${run}:${at}` });
    const plain = {
      records: 10 * RECORDS,
      ms: performance.now() - plainFrom,
      calls: await InsertsCheck.calls(marks, since, hosted),
    };
    clearTimeout(guard);
    await client.close();

    const line = (rows: number) =>
      BehindCheck.#line(
        measured.filter((held) => held.rows === rows).flatMap((held) => held.committed),
      );
    const [small, large] = [line(ROWS), line(10 * ROWS)];
    const ratio = large.each / small.each;
    if (!(ratio <= LINEAR))
      failures.push(
        small.fitted && large.fitted
          ? `a record reads ${ratio.toFixed(2)}x the documents at 10N rows: not linear`
          : `a record averages ${ratio.toFixed(2)}x the documents at 10N rows: committed pushes held one record count, so no slope is fitted and each is the documents a record averaged`,
      );
    const lostAt = (rows: number): number => {
      const of = measured.filter((held) => held.rows === rows);
      const total = of.reduce((sum, held) => sum + held.records, 0);
      return of.reduce((sum, held) => sum + held.lost, 0) / Math.max(1, total);
    };
    const [lostSmall, lostLarge] = [lostAt(ROWS), lostAt(10 * ROWS)];
    const lostRatio = lostLarge / Math.max(lostSmall, 1 / RECORDS);
    if (!(lostRatio <= LINEAR))
      failures.push(
        `lost push attempts a record ${lostSmall.toFixed(3)} at N rows, ${lostLarge.toFixed(3)} at 10N (${lostRatio.toFixed(2)}x, over ${LINEAR}x): optimistic concurrency losses grow with rows`,
      );

    const costs = measured.map((held) => ({
      records: held.records,
      rows: held.rows,
      pushes: held.pushes,
      perCall: held.read / held.pushes,
      perRecord: held.read / held.records,
    }));
    const row: Row = {
      browser: "node",
      scale,
      workload: "behind",
      ops: measured.reduce((sum, held) => sum + held.records, 0),
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      runs: measured,
      each: { small, large, ratio },
      costs,
      plain,
      settleMs,
      check: { pass: failures.length === 0, failures },
    };
    for (const held of measured)
      console.log(
        `check behind: k ${held.records} n ${held.rows}: ${held.pushes} pushes, ${held.read} read, ${held.pushMs.toFixed(0)} ms push, ${held.ms.toFixed(0)} ms`,
      );
    for (const cost of costs)
      console.log(
        `check behind: k ${cost.records} n ${cost.rows}: ${cost.pushes} calls read ${cost.perCall.toFixed(0)} a call, ${cost.perRecord.toFixed(1)} a record`,
      );
    console.log(`check behind: plain ${JSON.stringify(plain)}`);
    for (const held of measured)
      console.log(
        `check behind: k ${held.records} n ${held.rows}: ${held.committed.length} committed calls of ${held.committed.map((pushed) => `${pushed.records} records reading ${pushed.read}`).join(", ")}; ${held.lost} attempts lost`,
      );
    console.log(
      `check behind: a further record reads ${small.each.toFixed(2)} (a call ${small.fixed.toFixed(1)}), at 10N rows ${large.each.toFixed(2)} (a call ${large.fixed.toFixed(1)})`,
    );
    for (const failure of failures) console.error(`check behind: ${failure}`);
    const written = `${out}.backend.${scale}.behind.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(written, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
