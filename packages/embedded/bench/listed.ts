import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { convexToJson, type Value } from "convex/values";

import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Setting } from "./search";
import type { Carried } from "../../../docs/spec/fields/feeds.yaml";
import type { Held } from "../../../docs/spec/fields/pins.yaml";
import type { Cost, Detected, Hold, Lean } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("titles:seedMany");
const paged = makeFunctionReference<"query">("titles:paged");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");

const ROWS = 64;
const TITLE = "Document with a title of some length here";
const SEED = 100;
/** An open's bytes a row shown, in plain Convex's: {@link Lean} and {@link Carried}. */
const OPEN = 4;
/** A change's bytes, in plain Convex's answer of the same query ({@link Detected}, {@link Cost}). */
const CHANGE = 1.5;

type Page = { page: { _id: string; title: string }[]; isDone: boolean };

class Tally {
  readonly bytes = { open: 0, detect: 0, watch: 0, feed: 0, other: 0, frames: 0 };

  received(text: string): void {
    this.bytes.frames += text.length;
    const frame: unknown = JSON.parse(text);
    if (!Tally.record(frame) || frame.type !== "Transition" || !Array.isArray(frame.modifications))
      return;
    for (const modification of frame.modifications) {
      if (!Tally.record(modification) || modification.type !== "QueryUpdated") continue;
      const value = modification.value;
      const size = JSON.stringify(modification).length;
      const kind = !Tally.record(value)
        ? "other"
        : "registration" in value
          ? "open"
          : "detected" in value
            ? "detect"
            : "pageId" in value
              ? "watch"
              : "tails" in value
                ? "feed"
                : "other";
      this.bytes[kind] += size;
    }
  }

  take(): Tally["bytes"] {
    const taken = { ...this.bytes };
    for (const key of Object.keys(this.bytes) as (keyof Tally["bytes"])[]) this.bytes[key] = 0;
    return taken;
  }

  private static record(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
  }
}

/**
 * The `listed` check ({@link Detected}, {@link Lean}, {@link Hold}, {@link Held}); `bench/SPEC.md`
 * names what it counts.
 */
export class ListedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const guard = setTimeout(() => {
      console.error(`listed: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    if (out === undefined) {
      console.error("listed: the check reads the function log beside its report");
      process.exit(1);
    }
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const bounded = async <T>(what: string, waited: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const landed = await Promise.race([waited, late]);
      clearTimeout(timer);
      if (landed === undefined) failures.push(`${stage}: ${what} within ${settleMs} ms`);
      return landed;
    };
    const lists = [];
    for (const rows of [ROWS, 10 * ROWS]) {
      const list = `${run}:${rows}`;
      stage = `seed ${rows}`;
      for (let from = 0; from < rows; from += SEED)
        await hosted.mutation(seed, {
          run: list,
          n: Math.min(SEED, rows - from),
          title: TITLE,
          from,
        });
      const args: Record<string, Value> = {
        run: list,
        paginationOpts: { numItems: rows, cursor: null },
      };
      const plain = JSON.stringify(convexToJson((await hosted.query(paged, args)) as Value)).length;
      const tally = new Tally();
      const device = new Replica(join(stores, `listed-${run}`, `${rows}.db`), url, {
        taps: { received: (text) => tally.received(text) },
      });
      stage = `open ${rows}`;
      await device.open(true);
      await bounded(
        "the device to read online and idle",
        device.idle().then(() => true),
      );
      tally.take();
      const since = await marks.fence(hosted);
      device.watch(paged, args, () => {});
      await bounded(
        "the list to show every row",
        device.until<Page>(paged, args, (page) => page.page.length === rows),
      );
      await bounded(
        "the device to read idle once the list shows",
        device.idle().then(() => true),
      );
      const opened = tally.take();
      const held = await ListedCheck.held(marks, since, hosted);
      stage = `change ${rows}`;
      const [first] = (await hosted.query(ids, { run: list, count: 1 })) as { id: string }[];
      if (first === undefined) failures.push(`${stage}: the list holds no row`);
      else {
        await hosted.mutation(edit, { id: first.id, pos: 0, remove: 0, text: "x" });
        await bounded(
          "the list to show the edit",
          device.until<Page>(paged, args, (page) => page.page[0]?.title.startsWith("x") === true),
        );
        await bounded(
          "the device to read idle once the edit shows",
          device.idle().then(() => true),
        );
      }
      const changed = tally.take();
      await device.destroy();
      lists.push({
        rows,
        plain,
        plainPerRow: Math.round(plain / rows),
        opened,
        openedPerRow: Math.round(opened.open / rows),
        changed,
        detection: changed.open + changed.detect,
        held,
      });
    }
    clearTimeout(guard);
    const [small, large] = lists;
    const ratio =
      small === undefined || large === undefined
        ? Infinity
        : large.detection / Math.max(1, small.detection);
    const lean = small !== undefined && small.detection <= CHANGE * small.plain;
    const gate = {
      gate: "listed: bytes a detected open's subscription sends for one change",
      unit: "bytes per change",
      n: ROWS,
      m: 10 * ROWS,
      at: small?.detection,
      atM: large?.detection,
      plain: small?.plain,
      bound: `<= 1.5x, and <= ${CHANGE}x plain at ${ROWS}`,
      pass: ratio <= 1.5 && lean,
    };
    if (ratio > 1.5)
      failures.push(
        `a change to the list cost its open's subscription ${large?.detection} bytes at ${10 * ROWS} rows shown against ${small?.detection} at ${ROWS}`,
      );
    if (!lean)
      failures.push(
        `a change to the list of ${ROWS} cost its open's subscription ${small?.detection} bytes against plain Convex's ${small?.plain}`,
      );
    const open = {
      gate: "listed: bytes an open sends per row shown, against plain Convex's",
      unit: "bytes per row shown",
      n: ROWS,
      m: 10 * ROWS,
      at: small?.openedPerRow,
      atM: large?.openedPerRow,
      plain: small?.plainPerRow,
      plainM: large?.plainPerRow,
      bound: `<= ${OPEN}x plain`,
      pass:
        lists.length === 2 && lists.every((list) => list.openedPerRow <= OPEN * list.plainPerRow),
    };
    const perRow = (list: { rows: number; held: { written: number } } | undefined) =>
      list === undefined ? Infinity : list.held.written / list.rows;
    const holds = {
      gate: "listed: documents an open's embedded:page calls write per row shown",
      unit: "documents written per row shown",
      n: ROWS,
      m: 10 * ROWS,
      at: small?.held.written,
      atM: large?.held.written,
      bound: "per row <= 1.5x",
      pass: perRow(large) <= 1.5 * perRow(small),
    };
    if (!holds.pass)
      failures.push(
        `an open's embedded:page calls wrote ${large?.held.written} documents for ${10 * ROWS} rows shown against ${small?.held.written} for ${ROWS}`,
      );
    for (const list of lists)
      if (list.openedPerRow > OPEN * list.plainPerRow)
        failures.push(
          `an open of ${list.rows} rows sent ${list.openedPerRow} bytes a row shown against plain Convex's ${list.plainPerRow}`,
        );
    for (const failure of failures) console.error(`listed: ${failure}`);
    console.log(`gate ${JSON.stringify(gate)}`);
    console.log(`gate ${JSON.stringify(open)}`);
    console.log(`gate ${JSON.stringify(holds)}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "listed",
      phase: "once",
      ops: lists.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const result = {
      browser: "node",
      rows: [row],
      scale,
      lists,
      gate,
      open,
      holds,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.listed.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(result, null, 2));
    }
    console.log(JSON.stringify(lists));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /**
   * The `embedded:page` calls (holds and acks) completed from `since` on: how many, the documents
   * they wrote and read, ms.
   */
  static async held(
    this: void,
    marks: Marks,
    since: number,
    hosted: ConvexHttpClient,
  ): Promise<{ holds: number; written: number; read: number; ms: number }> {
    await marks.fence(hosted);
    const holds = marks
      .lines(since)
      .filter((event) => event.componentPath == null && event.identifier === "embedded:page");
    const sum = (of: (event: Record<string, unknown>) => number) =>
      holds.reduce((total, event) => total + of(event), 0);
    const usage = (event: Record<string, unknown>, key: string) =>
      Number(record(event.usageStats)?.[key] ?? 0);
    return {
      holds: holds.length,
      written: sum((event) => usage(event, "databaseWriteDocuments")),
      read: sum((event) => usage(event, "databaseReadDocuments")),
      ms: Math.round(sum((event) => Number(event.executionTime ?? 0) * 1000)),
    };
  }
}
