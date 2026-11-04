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
import { Frames } from "./touched";
import type { Setting } from "./search";
import type { Admitted } from "../../../docs/spec/mutations/replay.yaml";
import type { Cost, Watch } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const paged = makeFunctionReference<"query">("watch:paged");

const ROWS = 64;
const EDITS = 8;
/** Three of the sequencer's batches (`LIMITS.sequencerBatch`) of plain records, sent at once. */
const BATCH = 96;

type Page = { page: { n: number; body: string }[] };

/**
 * One edit: its pushes, each push's component calls, the observer's page answers before it shows
 * the change and in all, and its identity answers.
 */
interface Edit {
  readonly pushes: number;
  readonly calls: readonly number[];
  readonly shown: number;
  readonly answers: number;
  readonly identities: number;
}

/**
 * The answers a device's socket receives: each `QueryUpdated` of a `Transition`, its identity
 * read's apart from its pages', since the identity answers again once, when the first write stamps
 * the deployment's epoch.
 */
class Answers {
  count = 0;
  identity = 0;
  private readonly identities = new Set<unknown>();

  sent(text: string): void {
    const frame: unknown = JSON.parse(text);
    const modifications = Answers.field(frame, "modifications");
    if (Answers.field(frame, "type") !== "ModifyQuerySet" || !Array.isArray(modifications)) return;
    for (const modification of modifications) {
      const args = Answers.field(modification, "args");
      const request = Answers.field(Array.isArray(args) ? args[0] : undefined, "request");
      if (Answers.field(request, "kind") === "identity")
        this.identities.add(Answers.field(modification, "queryId"));
    }
  }

  received(text: string): void {
    const frame: unknown = JSON.parse(text);
    const modifications = Answers.field(frame, "modifications");
    if (Answers.field(frame, "type") !== "Transition" || !Array.isArray(modifications)) return;
    for (const modification of modifications) {
      if (Answers.field(modification, "type") !== "QueryUpdated") continue;
      if (this.identities.has(Answers.field(modification, "queryId"))) this.identity += 1;
      else this.count += 1;
    }
  }

  take(): { answers: number; identities: number } {
    const taken = { answers: this.count, identities: this.identity };
    this.count = 0;
    this.identity = 0;
    return taken;
  }

  private static field(value: unknown, key: string): unknown {
    return typeof value === "object" && value !== null ? Reflect.get(value, key) : undefined;
  }
}

/**
 * The `edited` check ({@link Admitted}, {@link Watch}, {@link Cost}): two devices hold the first page of 64
 * plain rows; one rewrites a row's plain field `EDITS` times, each once the other shows the last.
 * Counted off the function log and the observer's socket: the component calls each push of a
 * record makes (`linear/convex/calls.ts`), within one, the page answers the observer takes before
 * it shows a change, one, the page answers it receives a change, two (the change and the watch it
 * holds again), its first as any, and its identity read's answers, one at most, in the first
 * change; then `BATCH` such edits made
 * offline and sent at once make one component call a record, its settle.
 */
export class EditedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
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
    await hosted.mutation(seed, { run, count: ROWS, bytes: 32 });
    const args: Record<string, Value> = { run, paginationOpts: { numItems: ROWS, cursor: null } };
    const answers = new Answers();
    const frames = new Frames();
    const writer = new Replica(join(stores, `edited-${run}`, "writer.db"), url);
    const observer = new Replica(join(stores, `edited-${run}`, "observer.db"), url, {
      taps: {
        sent: (text) => {
          answers.sent(text);
          frames.sent(text);
        },
        received: (text) => {
          answers.received(text);
          frames.received(text);
        },
      },
    });
    for (const device of [writer, observer]) {
      stage = "open";
      await device.open(true);
      device.watch(paged, args, () => {});
      await device.until<Page>(paged, args, (page) => page.page.length === ROWS);
      await device.idle();
    }
    await frames.quiet();
    const edits: Edit[] = [];
    for (let edit = 0; edit < EDITS; edit += 1) {
      stage = `edit ${edit}`;
      const n = (edit * 7) % ROWS;
      const body = `${n}:edited ${edit}`;
      answers.take();
      const since = await marks.fence(hosted);
      await writer.mutation(bump, { run, n, body });
      await observer.until<Page>(paged, args, (page) => page.page.some((row) => row.body === body));
      const shown = answers.count;
      for (const device of [writer, observer]) await device.idle();
      await frames.quiet();
      await marks.fence(hosted);
      const pushes = marks
        .lines(since)
        .filter((event) => event.componentPath == null && event.identifier === "embedded:push");
      const calls = pushes.map((push) => EditedCheck.calls(push));
      edits.push({ pushes: pushes.length, calls, shown, ...answers.take() });
    }
    stage = "batch";
    await writer.online(false);
    const last = `batched ${BATCH - 1}`;
    for (let at = 0; at < BATCH; at += 1)
      await writer.mutation(bump, { run, n: at % ROWS, body: `batched ${at}` });
    const since = await marks.fence(hosted);
    await writer.online(true);
    await observer.until<Page>(paged, args, (page) => page.page.some((row) => row.body === last));
    for (const device of [writer, observer]) await device.idle();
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
    const [first, ...later] = edits;
    const pulls = {
      gate: "edited: page answers the observer receives per plain change",
      unit: "answers per change",
      n: EDITS,
      m: EDITS,
      at: first?.answers ?? Infinity,
      atM: later.reduce((top, edit) => Math.max(top, edit.answers), 0),
      bound: "each <= 2",
      pass: false,
    };
    pulls.pass = pulls.at <= 2 && pulls.atM <= 2;
    const before = {
      gate: "edited: page answers the observer takes before a plain change shows",
      unit: "answers before the change shows",
      n: EDITS,
      m: EDITS,
      at: first?.shown ?? Infinity,
      atM: later.reduce((top, edit) => Math.max(top, edit.shown), 0),
      bound: "each <= 1",
      pass: false,
    };
    before.pass = before.at <= 1 && before.atM <= 1;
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
      failures.push(
        `the observer received ${pulls.at} page answers for its first change and up to ${pulls.atM} for a later one, not at most 2`,
      );
    if (!before.pass)
      failures.push(
        `the observer took ${before.at} page answers before its first change showed and up to ${before.atM} before a later one, not 1`,
      );
    if (!batch.pass)
      failures.push(
        `${BATCH} plain records made ${batched} component calls in ${sent.length} pushes, not one each`,
      );
    const identities = edits.map((edit) => edit.identities);
    if (identities.slice(1).some((count) => count > 0) || (identities[0] ?? 0) > 1)
      failures.push(
        `the observer's identity read answered ${identities.join(",")} times a change, not at most once for the first`,
      );
    if (edits.some((edit) => edit.pushes !== 1))
      failures.push(`an edit took ${most((edit) => edit.pushes)} pushes, not 1`);
    for (const failure of failures) console.error(`edited: ${failure}`);
    console.log(`gate ${JSON.stringify(calls)}`);
    console.log(`gate ${JSON.stringify(pulls)}`);
    console.log(`gate ${JSON.stringify(before)}`);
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
      before,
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
