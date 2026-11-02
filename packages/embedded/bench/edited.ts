import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { record } from "../src/lib/record";
import { Calls } from "./linear/convex/calls";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Setting } from "./search";
import type { Admitted } from "../../../docs/spec/mutations/replay.yaml";
import type { Detected } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const paged = makeFunctionReference<"query">("watch:paged");

const ROWS = 64;
const EDITS = 8;
/** Three of the sequencer's batches (`LIMITS.sequencerBatch`) of plain records, sent at once. */
const BATCH = 96;

type Page = { page: { n: number; body: string }[] };

/** One edit: the pushes it took, each push's component calls, and the observer's page answers. */
interface Edit {
  readonly pushes: number;
  readonly calls: readonly number[];
  readonly answers: number;
}

/** The page answers a device's socket receives: each `QueryUpdated` of a `Transition`. */
class Answers {
  count = 0;

  received(text: string): void {
    const frame: unknown = JSON.parse(text);
    const modifications = Answers.field(frame, "modifications");
    if (Answers.field(frame, "type") !== "Transition" || !Array.isArray(modifications)) return;
    for (const modification of modifications)
      if (Answers.field(modification, "type") === "QueryUpdated") this.count += 1;
  }

  take(): number {
    const taken = this.count;
    this.count = 0;
    return taken;
  }

  private static field(value: unknown, key: string): unknown {
    return typeof value === "object" && value !== null ? Reflect.get(value, key) : undefined;
  }
}

/**
 * The `edited` check ({@link Admitted}, {@link Detected}): two devices hold the first page of 64
 * plain rows; one rewrites a row's plain field `EDITS` times, each once the other shows the last.
 * Counted off the function log and the observer's socket: the component calls each push of a
 * record makes (`linear/convex/calls.ts`), within one, and the page answers the observer receives a
 * change, within one, as Convex's client receives one query result; then `BATCH` such edits made
 * offline and sent at once make one component call a record, its settle.
 */
export class EditedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const guard = setTimeout(() => {
      console.error(`edited: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    if (out === undefined) {
      console.error("edited: the check reads the function log beside its report");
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
    await hosted.mutation(seed, { run, count: ROWS, bytes: 32 });
    const args: Record<string, Value> = { run, paginationOpts: { numItems: ROWS, cursor: null } };
    const answers = new Answers();
    const writer = new Replica(join(stores, `edited-${run}`, "writer.db"), url);
    const observer = new Replica(join(stores, `edited-${run}`, "observer.db"), url, {
      taps: { received: (text) => answers.received(text) },
    });
    for (const device of [writer, observer]) {
      stage = "open";
      await device.open(true);
      device.watch(paged, args, () => {});
      await bounded(
        "the page to show every row",
        device.until<Page>(paged, args, (page) => page.page.length === ROWS),
      );
      await bounded(
        "the device to read idle",
        device.idle().then(() => true),
      );
    }
    const edits: Edit[] = [];
    for (let edit = 0; edit < EDITS; edit += 1) {
      stage = `edit ${edit}`;
      const n = (edit * 7) % ROWS;
      const body = `${n}:edited ${edit}`;
      answers.take();
      const since = await marks.fence(hosted);
      await writer.mutation(bump, { run, n, body });
      await bounded(
        "the observer to show the edit",
        observer.until<Page>(paged, args, (page) => page.page.some((row) => row.body === body)),
      );
      for (const device of [writer, observer])
        await bounded(
          "the devices to read idle",
          device.idle().then(() => true),
        );
      await marks.fence(hosted);
      const pushes = marks
        .lines(since)
        .filter((event) => event.componentPath == null && event.identifier === "embedded:push");
      const calls = pushes.map((push) => EditedCheck.calls(push));
      edits.push({ pushes: pushes.length, calls, answers: answers.take() });
    }
    stage = "batch";
    await writer.online(false);
    const last = `batched ${BATCH - 1}`;
    for (let at = 0; at < BATCH; at += 1)
      await writer.mutation(bump, { run, n: at % ROWS, body: `batched ${at}` });
    const since = await marks.fence(hosted);
    await writer.online(true);
    await bounded(
      "the observer to show the batch",
      observer.until<Page>(paged, args, (page) => page.page.some((row) => row.body === last)),
    );
    for (const device of [writer, observer])
      await bounded(
        "the devices to read idle",
        device.idle().then(() => true),
      );
    await marks.fence(hosted);
    const sent = marks
      .lines(since)
      .filter((event) => event.componentPath == null && event.identifier === "embedded:push");
    const batched = sent.reduce((sum, push) => sum + EditedCheck.calls(push), 0);
    await writer.destroy();
    await observer.destroy();
    clearTimeout(guard);
    const most = (of: (edit: Edit) => number) =>
      edits.reduce((top, edit) => Math.max(top, of(edit)), 0);
    const component = most((edit) => Math.max(0, ...edit.calls));
    const calls = {
      gate: "edited: component calls a push of a plain record makes",
      unit: "component calls per push",
      n: EDITS,
      m: EDITS,
      at: component,
      atM: component,
      bound: "<= 1",
      pass: false,
    };
    calls.pass = calls.at <= 1;
    const pulls = {
      gate: "edited: page answers the observer receives per plain change",
      unit: "answers per change",
      n: EDITS,
      m: EDITS,
      at: most((edit) => edit.answers),
      atM: most((edit) => edit.answers),
      bound: "<= 1",
      pass: false,
    };
    pulls.pass = pulls.at <= 1;
    const batch = {
      gate: "edited: component calls a batch of plain records makes, per record",
      unit: "component calls per record",
      n: BATCH,
      m: BATCH,
      at: batched / BATCH,
      atM: batched / BATCH,
      bound: "<= 1",
      pass: false,
    };
    batch.pass = batch.at <= 1;
    if (!calls.pass)
      failures.push(`a push of a plain record made ${calls.at} component calls, not at most 1`);
    if (!pulls.pass)
      failures.push(`the observer received ${pulls.at} page answers for one change, not at most 1`);
    if (!batch.pass)
      failures.push(
        `${BATCH} plain records made ${batched} component calls in ${sent.length} pushes, not one each`,
      );
    if (edits.some((edit) => edit.pushes !== 1))
      failures.push(`an edit took ${most((edit) => edit.pushes)} pushes, not 1`);
    for (const failure of failures) console.error(`edited: ${failure}`);
    console.log(`gate ${JSON.stringify(calls)}`);
    console.log(`gate ${JSON.stringify(pulls)}`);
    console.log(`gate ${JSON.stringify(batch)}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "edited",
      phase: "once",
      ops: edits.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const result = {
      browser: "node",
      rows: [row],
      scale,
      edits,
      calls,
      pulls,
      batch: { ...batch, pushes: sent.length, calls: batched },
      check: { pass: failures.length === 0, failures },
    };
    const path = `${out}.backend.${scale}.edited.json`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, JSON.stringify(result, null, 2));
    console.log(JSON.stringify(edits));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** The component calls one push completion logged (`Calls`). */
  static calls(this: void, push: Record<string, unknown>): number {
    return (Array.isArray(push.logLines) ? push.logLines : []).filter((line) => {
      const messages = record(line)?.messages;
      return Array.isArray(messages) && messages.join(" ").includes(Calls.MARK);
    }).length;
  }
}
