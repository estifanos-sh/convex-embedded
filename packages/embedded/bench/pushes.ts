import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import { Marks } from "./marks";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Capability } from "../../../docs/spec/fields/disclosure.yaml";
import type { Carried, Disclosed, Written } from "../../../docs/spec/fields/pins.yaml";
import type { Seeded } from "../../../docs/spec/fields/sequencer.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const typeAll = makeFunctionReference<"mutation">("notes:typeAll");
const list = makeFunctionReference<"query">("notes:list");
const type = makeFunctionReference<"mutation">("notes:type");
const stats = makeFunctionReference<"query">("sequencer:stats");

const PAGE = 50;
/** The collaborative columns `notes:list` reads of each note it returns ({@link Capability}). */
const DISCLOSED = ["body"] as const;

type Page = { page: { _id: string }[]; isDone: boolean; continueCursor: string };
type Push = { at: number; written: number; ms: number };
type Session = {
  pushes: number;
  written: number;
  edit: {
    settledMs: number;
    written: number;
    pushes: number;
    sequencer: Record<string, number>;
  };
};

/**
 * The `pushes` product check: `scale` notes, half typed into, so half the bodies a page discloses
 * stand at seq 0 ({@link Disclosed}). Device `rest` pages every note, goes idle and types once: its
 * pushes before the keystroke write one first pin for each field its pages disclose past seq 0,
 * counted off the deployment's fields, and none for the rest ({@link Written}). Device `backlog` types as its last page lands: the keystroke's call writes
 * no more than `rest`'s ({@link Carried}), and the term `rest`'s keystroke wakes starts its batch
 * with no listing of its own ({@link Seeded}). Counted off the function log.
 */
export class PushesCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const failures: string[] = [];
    const guard = setTimeout(() => {
      console.error(`pushes: stalled past its guard at ${stage}: ${JSON.stringify(failures)}`);
      process.exit(1);
    }, guardMs);
    if (out === undefined) {
      console.error("pushes: the check reads the function log beside its report");
      process.exit(1);
    }
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const ids: string[] = [];
    for (let from = 0; from < scale; from += 100)
      ids.push(
        ...((await hosted.mutation(seed, { run, count: Math.min(100, scale - from) })) as string[]),
      );
    const typed = ids.slice(0, Math.ceil(ids.length / 2));
    for (let from = 0; from < typed.length; from += 100)
      await hosted.mutation(typeAll, { ids: typed.slice(from, from + 100), text: "x" });
    const seqs = await Promise.all(
      ids.flatMap((id) =>
        DISCLOSED.map(
          async (column) =>
            record(await hosted.query(stats, { field: Lineage.ref("notes", id, column) }))?.seq,
        ),
      ),
    );
    const pinned = seqs.filter((seq) => typeof seq === "number" && seq > 0).length;
    if (pinned === 0) failures.push("seed: no field the pages disclose stands past seq 0");
    const sessions: Record<string, Session> = {};
    for (const [index, name] of (["rest", "backlog"] as const).entries()) {
      const device = new Replica(join(stores, `pushes-${run}`, `${name}.db`), url);
      const since = Date.now() / 1000;
      await device.open(true);
      const bounded = async <T>(what: string, wait: Promise<T>): Promise<void> => {
        stage = `${name}: ${what}`;
        let timer: ReturnType<typeof setTimeout> | undefined;
        const late = new Promise<false>((resolve) => {
          timer = setTimeout(() => resolve(false), settleMs);
        });
        const landed = await Promise.race([wait.then(() => true), late]);
        clearTimeout(timer);
        if (!landed)
          failures.push(
            `${stage}: not within ${settleMs} ms: ${device.fault ?? JSON.stringify(device.state())}`,
          );
      };
      const stops: (() => void)[] = [];
      let cursor: string | null = null;
      for (let k = 0; ; k += 1) {
        const args = { run, paginationOpts: { numItems: PAGE, cursor } };
        stops.push(device.watch(list, args, () => {}));
        let page: Page | undefined;
        await bounded(
          `page ${k}`,
          device
            .until<Page>(list, args, (answer) => answer.page.length > 0 || answer.isDone)
            .then((answer) => {
              page = answer;
            }),
        );
        if (page === undefined || page.isDone) break;
        cursor = page.continueCursor;
      }
      if (name === "rest") await bounded("idle", device.idle());
      const settledFrom = device.settled.length;
      const asked = Date.now() / 1000;
      const editStarted = performance.now();
      await bounded(
        "keystroke",
        device.mutation(type, { id: typed[index] ?? ids[0] ?? "", text: "k" }),
      );
      await bounded("settled", device.holding(device.settled, settledFrom + 1));
      const settledMs = performance.now() - editStarted;
      const settled = Date.now() / 1000;
      await bounded("idle after", device.idle());
      const idled = Date.now() / 1000;
      for (const stop of stops) stop();
      await device.destroy();
      const pushes = await PushesCheck.pushes(marks, since, hosted);
      const sequencer: Record<string, number> = {};
      const runs = marks
        .lines(asked)
        .filter((event) => event.componentPath === "embedded" && Number(event.timestamp) <= idled)
        .sort((a, b) => Number(a.executionTimestamp) - Number(b.executionTimestamp));
      for (const event of runs) {
        const name = String(event.identifier);
        sequencer[name] = (sequencer[name] ?? 0) + 1;
      }
      const placed = runs.findIndex((event) => event.identifier === "sequencer:sequence");
      const listed = runs.slice(0, placed).filter((event) => event.identifier === "jobs:queued");
      const before = pushes.filter((push) => push.at < asked);
      const edit = pushes.filter((push) => push.at >= asked && push.at <= settled).at(-1);
      sessions[name] = {
        pushes: pushes.length,
        written: pushes.reduce((sum, push) => sum + push.written, 0),
        edit: {
          settledMs,
          written: edit?.written ?? 0,
          pushes: pushes.filter((push) => push.at >= asked && push.at <= settled).length,
          sequencer,
        },
      };
      if (name === "rest") {
        const idle = before.reduce((sum, push) => sum + push.written, 0);
        if (idle !== pinned)
          failures.push(
            `rest: ${before.length} pushes wrote ${idle} documents before the device wrote anything, not the ${pinned} first pins of the disclosed fields past seq 0`,
          );
      }
      if (edit === undefined) failures.push(`${name}: no push answered the keystroke`);
      if (name === "rest" && (placed < 0 || listed.length > 0))
        failures.push(
          `rest: the keystroke's batch ran after ${listed.length} listings of its term: ${JSON.stringify(sequencer)}`,
        );
    }
    clearTimeout(guard);
    const rest = sessions.rest?.edit.written ?? 0;
    const backlog = sessions.backlog?.edit.written ?? 0;
    if (backlog > rest)
      failures.push(
        `backlog: the keystroke's push wrote ${backlog} documents, the same keystroke at rest ${rest}`,
      );
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "pushes",
      phase: "once",
      ops: 2,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      pinned,
      counts: sessions,
      check: { pass: failures.length === 0, failures },
    };
    const at = `${out}.backend.${scale}.pushes.json`;
    mkdirSync(dirname(at), { recursive: true });
    writeFileSync(at, JSON.stringify(report, null, 2));
    console.log(
      `check pushes: ${JSON.stringify({ pinned, ...sessions })}`,
      JSON.stringify(failures),
    );
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Each `embedded:push` that completed from `since` on, in order: when, documents written, ms. */
  static async pushes(marks: Marks, since: number, hosted: ConvexHttpClient): Promise<Push[]> {
    await marks.fence(hosted);
    return marks
      .lines(since)
      .filter((event) => event.componentPath == null && event.identifier === "embedded:push")
      .map((event) => ({
        at: Number(event.timestamp),
        written: Number(record(event.usageStats)?.databaseWriteDocuments ?? 0),
        ms: Number(event.executionTime ?? 0) * 1000,
      }))
      .sort((a, b) => a.at - b.at);
  }
}
