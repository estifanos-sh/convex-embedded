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
import { Frames } from "./touched";
import type { Setting } from "./search";
import type { Cost, Lean, Stateless, Watch } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("titles:seedMany");
const paged = makeFunctionReference<"query">("titles:paged");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");

const ROWS = 64;
const TITLE = "Document with a title of some length here";
const SEED = 100;
/** An open's bytes a row shown, in plain Convex's: {@link Lean}. */
const OPEN = 4;

type Page = { page: { _id: string; title: string }[]; isDone: boolean };

class Tally {
  readonly bytes = { open: 0, watch: 0, feed: 0, other: 0, frames: 0 };
  /** {@link Lean}: an open answer's bytes by what carries them. */
  readonly parts = { caps: 0, fields: 0, named: 0, part: 0, spans: 0, rest: 0 };
  /** The answers of each kind, and the fields the feed answers named. */
  readonly answers = { open: 0, watch: 0, feed: 0, other: 0, fields: 0 };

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
        : "spans" in value
          ? "open"
          : "fingerprints" in value
            ? "watch"
            : "tails" in value
              ? "feed"
              : "other";
      this.bytes[kind] += size;
      this.answers[kind] += 1;
      if (kind === "open" && Tally.record(value)) this.split(value);
      if (kind === "feed" && Tally.record(value) && Array.isArray(value.tails))
        this.answers.fields += value.tails.filter((tail) => tail !== null).length;
    }
  }

  private split(value: Record<string, unknown>): void {
    const length = (part: unknown) => (part === undefined ? 0 : JSON.stringify(part).length);
    const spans = length(value.spans);
    let counted = spans;
    this.parts.spans += spans;
    for (const page of Array.isArray(value.pages) ? value.pages : []) {
      if (!Tally.record(page)) continue;
      const part = length(page.result) + length(page.resultKeys) + length(page.resultRows);
      this.parts.part += part;
      counted += part;
      for (const change of Array.isArray(page.changes) ? page.changes : []) {
        if (!Tally.record(change)) continue;
        const { caps, fields, ...named } = change;
        const [capped, carried, naming] = [length(caps), length(fields), length(named)];
        this.parts.caps += capped;
        this.parts.fields += carried;
        this.parts.named += naming;
        counted += capped + carried + naming;
      }
    }
    this.parts.rest += length(value) - counted;
  }

  /** Every page and feed answer counted: what a change costs the device. */
  static changed(bytes: Tally["bytes"]): number {
    return bytes.open + bytes.watch + bytes.feed;
  }

  take(): Tally["bytes"] {
    const taken = { ...this.bytes };
    for (const key of Object.keys(this.bytes) as (keyof Tally["bytes"])[]) this.bytes[key] = 0;
    return taken;
  }

  answered(): Tally["answers"] {
    const taken = { ...this.answers };
    for (const key of Object.keys(this.answers) as (keyof Tally["answers"])[])
      this.answers[key] = 0;
    return taken;
  }

  private static record(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
  }
}

/**
 * The `listed` check ({@link Watch}, {@link Cost}, {@link Lean}, {@link Stateless});
 * `bench/SPEC.md` names what it counts.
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
      const frames = new Frames();
      const device = new Replica(join(stores, `listed-${run}`, `${rows}.db`), url, {
        taps: {
          sent: (text) => frames.sent(text),
          received: (text) => {
            tally.received(text);
            frames.received(text);
          },
        },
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
      await bounded("every query the open asked to answer", frames.quiet());
      const opened = tally.take();
      const parts = { ...tally.parts };
      tally.answered();
      const held = await ListedCheck.written(marks, since, hosted);
      const openRuns = await ListedCheck.runs(marks, since, hosted);
      stage = `reconnect ${rows}`;
      frames.take();
      const dropped = await marks.fence(hosted);
      await device.online(false);
      await device.replication((state) => state.status !== "online");
      await device.online(true);
      await bounded(
        "the device to read idle once reconnected",
        device.idle().then(() => true),
      );
      await bounded("every query the reconnect asked to answer", frames.quiet());
      const reconnected = {
        added: frames.take(),
        bytes: tally.take(),
        ...(await ListedCheck.runs(marks, dropped, hosted)),
      };
      tally.answered();
      stage = `change ${rows}`;
      const edits = (await hosted.query(ids, { run: list, count: 2 })) as { id: string }[];
      const changes = [];
      for (const [at, row] of edits.entries()) {
        const before = await marks.fence(hosted);
        await hosted.mutation(edit, { id: row.id, pos: 0, remove: 0, text: "x" });
        await bounded(
          "the list to show the edit",
          device.until<Page>(paged, args, (page) => page.page[at]?.title.startsWith("x") === true),
        );
        await bounded(
          "the device to read idle once the edit shows",
          device.idle().then(() => true),
        );
        const bytes = tally.take();
        changes.push({
          bytes,
          answers: tally.answered(),
          received: Tally.changed(bytes),
          ...(await ListedCheck.runs(marks, before, hosted)),
        });
      }
      if (changes.length < 2) failures.push(`${stage}: the list holds fewer than two rows`);
      await device.destroy();
      lists.push({
        rows,
        plain,
        plainPerRow: Math.round(plain / rows),
        opened,
        openedPerRow: Math.round(opened.open / rows),
        parts,
        openRuns,
        reconnected,
        changes,
        held,
      });
    }
    clearTimeout(guard);
    const [small, large] = lists;
    const change = (list: { changes: { received: number }[] } | undefined, at: number) =>
      list?.changes[at]?.received ?? Infinity;
    const gate = {
      gate: "listed: bytes the device receives for a one-row change, against plain Convex's answer",
      unit: "bytes per change",
      n: ROWS,
      m: 10 * ROWS,
      at: small?.changes.map((each) => each.received),
      atM: large?.changes.map((each) => each.received),
      plain: small?.plain,
      plainM: large?.plain,
      bound: "every change < plain Convex's answer of the query",
      pass:
        lists.length === 2 &&
        lists.every((list) => [0, 1].every((at) => change(list, at) < list.plain)),
    };
    for (const list of lists)
      for (const at of [0, 1])
        if (!(change(list, at) < list.plain))
          failures.push(
            `change ${at + 1} to the list of ${list.rows} cost the device ${change(list, at)} bytes against plain Convex's ${list.plain}`,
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
    const writes = {
      gate: "listed: documents an open's embedded:push calls write per row shown",
      unit: "documents written per row shown",
      n: ROWS,
      m: 10 * ROWS,
      at: small?.held.written,
      atM: large?.held.written,
      bound: "per row <= 1.5x",
      pass: perRow(large) <= 1.5 * perRow(small),
    };
    if (!writes.pass)
      failures.push(
        `an open's embedded:push calls wrote ${large?.held.written} documents for ${10 * ROWS} rows shown against ${small?.held.written} for ${ROWS}`,
      );
    for (const list of lists)
      if (list.openedPerRow > OPEN * list.plainPerRow)
        failures.push(
          `an open of ${list.rows} rows sent ${list.openedPerRow} bytes a row shown against plain Convex's ${list.plainPerRow}`,
        );
    for (const failure of failures) console.error(`listed: ${failure}`);
    console.log(`gate ${JSON.stringify(gate)}`);
    console.log(`gate ${JSON.stringify(open)}`);
    console.log(`gate ${JSON.stringify(writes)}`);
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
      writes,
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

  /** The runs of `embedded:pull`, the documents they read, and the calls of `embedded:page` from `since` on. */
  static async runs(
    this: void,
    marks: Marks,
    since: number,
    hosted: ConvexHttpClient,
  ): Promise<{ pulls: number; read: number }> {
    await marks.fence(hosted);
    const pulls = marks
      .lines(since)
      .filter((event) => event.componentPath == null && event.identifier === "embedded:pull");
    const read = pulls.reduce(
      (total, event) => total + Number(record(event.usageStats)?.databaseReadDocuments ?? 0),
      0,
    );
    return { pulls: pulls.length, read };
  }

  /**
   * The `embedded:push` calls (capability opens) completed from `since`
   * on: how many, the documents they wrote and read, ms.
   */
  static async written(
    this: void,
    marks: Marks,
    since: number,
    hosted: ConvexHttpClient,
  ): Promise<{ calls: number; written: number; read: number; ms: number }> {
    await marks.fence(hosted);
    const calls = marks
      .lines(since)
      .filter((event) => event.componentPath == null && event.identifier === "embedded:push");
    const sum = (of: (event: Record<string, unknown>) => number) =>
      calls.reduce((total, event) => total + of(event), 0);
    const usage = (event: Record<string, unknown>, key: string) =>
      Number(record(event.usageStats)?.[key] ?? 0);
    return {
      calls: calls.length,
      written: sum((event) => usage(event, "databaseWriteDocuments")),
      read: sum((event) => usage(event, "databaseReadDocuments")),
      ms: Math.round(sum((event) => Number(event.executionTime ?? 0) * 1000)),
    };
  }
}
