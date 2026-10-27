import { execFile } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, watch, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { promisify } from "node:util";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { record, text } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row as Measured } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Instruments } from "./linear/threaded";
import { FOREIGN } from "./linear/tamper";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Reset as ResetLaw } from "../../../docs/spec/sync/collection.md";
import type { Begin, Ended, Slices } from "../../../docs/spec/sync/reset.md";

const seed = makeFunctionReference<"mutation">("resets:seed");
const edit = makeFunctionReference<"mutation">("resets:edit");
const rows = makeFunctionReference<"query">("resets:rows");
const mark = makeFunctionReference<"mutation">("sequencer:mark");
const standing = makeFunctionReference<"query">("sequencer:standing");
const titleSeed = makeFunctionReference<"mutation">("titles:seed");
const titleSearch = makeFunctionReference<"query">("titles:search");
const titleIds = makeFunctionReference<"query">("titles:ids");

const MISMATCH = "EMBEDDED_PROTOCOL_MISMATCH";
/** The rows of every kind a device writes and the check compares. */
const ROWS = 3;
/** What the deployment's bulk texts weigh together: past what one slice reads (16 MiB). */
const BULK_BYTES = 24 << 20;
const WORD = "zebra";

type Json = Record<string, unknown>;
interface Kinds {
  run: string;
  text: string;
  count: number;
  set: number[];
  map: Json;
  list: { n: number; v: number }[];
  tree: unknown[];
}

/** One slice of a reset, as the function log reports its execution. */
interface Slice {
  documentsRead: number;
  bytesRead: number;
  documentsWritten: number;
  bytesWritten: number;
  ms: number;
}

/** What one device's session sent: its identity reads and the resets it began. */
class Sent {
  identities = 0;
  resets = 0;

  readonly tap = (frame: string): void => {
    const parsed = record(JSON.parse(frame));
    if (parsed?.type === "ModifyQuerySet" && Array.isArray(parsed.modifications)) {
      for (const change of parsed.modifications) {
        const fields = record(change);
        if (fields?.type !== "Add" || fields.udfPath !== "embedded:pull") continue;
        if (Sent.#kind(fields.args) === "identity") this.identities += 1;
      }
    }
    if (parsed?.type === "Mutation" && parsed.udfPath === "embedded:push")
      if (Sent.#kind(parsed.args) === "reset") this.resets += 1;
  };

  static #kind(args: unknown): unknown {
    const [first] = Array.isArray(args) ? args : [];
    return record(record(first)?.request)?.kind;
  }
}

/**
 * The `reset` product check: {@link Begin}, {@link Slices}, {@link Ended}, {@link ResetLaw},
 * Principles 3,
 * 4 and 8. A device writes rows of every kind (a text, a count, a set, a map, a list and a tree,
 * and a searched title), the deployment writes bulk texts past what one slice of the reset reads,
 * and then the component's stamp names another wire contract (`convex import` of the `contracts`
 * table, as an operator would write it): what a release that rotates the contract leaves.
 *
 * 1. `detect`: the deployment still serves the state it holds; a fresh device's identity read
 *    answers `resetting`, it begins the reset once and reads its identity once, holding that read
 *    until the reset ends; the reset runs in slices (counted from the function log) to the stamp;
 *    every answer a hosted watch received is the old state, the refusal, or the reset state, never
 *    a mix; the device's first answer is the reset state; the app's plain columns and rows stand,
 *    every collaborative field is its kind's empty value, the search finds no title; a write
 *    after it lands, and another fresh device converges on it. Each refusal of the device's own
 *    round trips reaches it only after the identity answer that the reset ended (`Tamper.late`),
 *    an order Convex may send them in: the device reads its identity once more for them, and
 *    none is left held.
 * 2. `held`: the stamp says a reset runs and no slice is scheduled: a hosted query and a hosted
 *    mutation are refused `EMBEDDED_PROTOCOL_MISMATCH`, and the next device's reset schedules the
 *    slice again, which runs it to the end; a write that device makes before it ends lands after.
 * 3. `standing`: a device whose identity read answered `current` stays open while the operator's
 *    stamp says a reset runs again: the refusal of its next write is the only event it sees, and it
 *    reads its identity again once, revives the reset, and its write lands after.
 */
export class ResetCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "reset");
    verdict.watch();
    let phase = "seed";
    let diagnose = (): string => "";
    const guard = setTimeout(
      () => verdict.fail(`the reset check stalled past its guard at ${phase}${diagnose()}`),
      guardMs,
    );
    if (out === undefined) verdict.fail("the reset check reads the function log beside its report");
    const log = `${out}.backend.functions.jsonl`;
    const started = performance.now();
    const failures: string[] = [];
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const device = (name: string, instruments: Instruments = {}) =>
      new Replica(join(stores, `reset-${name}-${run}.db`), url, instruments);

    const writer = device("writer");
    await writer.open(true);
    for (let n = 0; n < ROWS; n += 1) await writer.mutation(seed, { run, n, text: `${WORD} ${n}` });
    await writer.mutation(titleSeed, { run, n: 0, title: `${WORD} crossing` });
    await writer.until<Kinds[]>(rows, { run }, (answer) => answer.length === ROWS);
    await writer.idle();
    const size = Math.min(1 << 20, Math.ceil(BULK_BYTES / scale));
    for (let n = 0; n < scale; n += 1)
      await hosted.mutation(seed, { run: `${run}:bulk`, n, text: "x".repeat(size) });
    const before = (await hosted.query(rows, { run })) as Kinds[];
    const searchedBefore = ((await hosted.query(titleSearch, { run, query: WORD })) as Json[])
      .length;
    const standingBefore = await hosted.query(standing, {});
    await writer.close();

    phase = "detect";
    const since = Date.now() / 1000;
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    const standingStale = await hosted.query(standing, {});
    const staleRead = await hosted.query(rows, { run }).then(
      () => undefined,
      (error: unknown) => ResetCheck.code(error),
    );
    const staleWrite = await hosted.mutation(edit, { run, suffix: "?" }).then(
      () => undefined,
      (error: unknown) => ResetCheck.code(error),
    );
    const standingRefused = await hosted.query(standing, {});
    const seen: unknown[] = [];
    const unwatch = live.onUpdate(
      rows,
      { run },
      (answer) => seen.push(answer),
      (error) => seen.push(ResetCheck.code(error)),
    );
    const current = ResetCheck.current(live);
    const sent = new Sent();
    const reader = device("reader", { taps: { sent: sent.tap }, late: true });
    const firsts: Kinds[][] = [];
    await reader.open(true);
    const stopFirst = reader.watch<Kinds[]>(rows, { run }, (answer) => firsts.push(answer));
    await current;
    phase = "reset";
    diagnose = () =>
      `: the device ${JSON.stringify(reader.state())} answered ${JSON.stringify(firsts)}`;
    const after = await reader.until<Kinds[]>(
      rows,
      { run },
      (answer) => answer.length === ROWS && answer.every((row) => row.text === ""),
    );
    unwatch();
    const detectLate = await reader.tamper(null);
    const resetMs = Math.round(performance.now() - started);
    const afterHosted = (await hosted.query(rows, { run })) as Kinds[];
    const searchedAfter = ((await hosted.query(titleSearch, { run, query: WORD })) as Json[])
      .length;
    const titles = (await hosted.query(titleIds, { run })) as { title: string }[];
    const detectSent = { identities: sent.identities, resets: sent.resets };
    // The device's watch holds the rows its edit runs on locally.
    const answered = firsts.slice();
    await reader.idle();
    await reader.mutation(edit, { run, suffix: "!" });
    await reader.idle();
    phase = "edit";
    const local: unknown[] = [];
    const stopLocal = reader.watch(rows, { run }, (answer) => local.push(answer));
    stopFirst();
    diagnose = () =>
      `: the device ${JSON.stringify(reader.state())} read ${JSON.stringify(local.map((answer) => JSON.stringify(answer).slice(0, 60)))}`;
    const edited = await ResetCheck.landed(live, run);
    stopLocal();
    phase = "converge";
    const late = device("late");
    await late.open(true);
    const converged = await late.until<Kinds[]>(
      rows,
      { run },
      (answer) => JSON.stringify(answer) === JSON.stringify(edited),
    );
    await late.destroy();
    phase = "slices";
    diagnose = () => "";
    const detected = await ResetCheck.slices(log, since, hosted);

    phase = "held";
    const held = `${run}:held`;
    for (let n = 0; n < ROWS; n += 1) await reader.mutation(seed, { run: held, n, text: `${n}` });
    await reader.until<Kinds[]>(rows, { run: held }, (answer) => answer.length === ROWS);
    await reader.idle();
    diagnose = () => "";
    await reader.destroy();
    const heldSince = Date.now() / 1000;
    await ResetCheck.stamp({ wire: CURRENT_WIRE_CONTRACT_ID, resetting: true });
    const standingHeld = await hosted.query(standing, {});
    const queryCode = await hosted.query(rows, { run: held }).then(
      () => undefined,
      (error: unknown) => ResetCheck.code(error),
    );
    const mutationCode = await hosted.mutation(edit, { run: held, suffix: "?" }).then(
      () => undefined,
      (error: unknown) => ResetCheck.code(error),
    );
    let standingRevived = false;
    const revived = ResetCheck.current(live).then(() => {
      standingRevived = true;
    });
    const heldSent = new Sent();
    const reviver = device("reviver", { taps: { sent: heldSent.tap }, late: true });
    await reviver.open(true);
    await reviver.mutation(seed, { run: `${run}:late`, n: 0, text: WORD });
    diagnose = () =>
      `: the stamp ${standingRevived ? "read current again" : "did not read current again"}, the reviver sent ${heldSent.identities} identity reads and ${heldSent.resets} resets, and is ${JSON.stringify(reviver.state())}`;
    phase = "held reset";
    await revived;
    phase = "held answer";
    const heldAfter = await reviver.until<Kinds[]>(
      rows,
      { run: held },
      (answer) => answer.length === ROWS && answer.every((row) => row.text === ""),
    );
    phase = "held push";
    await reviver.idle();
    diagnose = () => "";
    const heldLate = await reviver.tamper(null);
    await reviver.destroy();
    phase = "held slices";
    const heldSlices = await ResetCheck.slices(log, heldSince, hosted);

    phase = "standing";
    const standingSent = new Sent();
    const standingDevice = device("standing", { taps: { sent: standingSent.tap } });
    await standingDevice.open(true);
    await standingDevice.idle();
    const restamped = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: CURRENT_WIRE_CONTRACT_ID, resetting: true });
    const standingRun = `${run}:standing`;
    await standingDevice.mutation(seed, { run: standingRun, n: 0, text: WORD });
    diagnose = () =>
      `: the standing device sent ${standingSent.identities} identity reads and ${standingSent.resets} resets, and is ${JSON.stringify(standingDevice.state())}`;
    phase = "standing reset";
    await restamped;
    phase = "standing push";
    await standingDevice.idle();
    diagnose = () => "";
    await standingDevice.destroy();
    const standingRows = (await hosted.query(rows, { run: standingRun })) as Kinds[];
    await live.close();
    clearTimeout(guard);

    const empty = (row: Kinds) =>
      row.text === "" &&
      row.count === 0 &&
      row.set.length === 0 &&
      Object.keys(row.map).length === 0 &&
      row.list.length === 0 &&
      row.tree.length === 0;
    const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
    const mixed = seen.filter(
      (answer) => answer !== MISMATCH && !same(answer, before) && !same(answer, afterHosted),
    );
    const check = (ok: boolean, failure: string) => {
      if (!ok) failures.push(failure);
    };
    check(standingBefore === "current", `before the tamper the standing was ${standingBefore}`);
    check(
      before.length === ROWS && before.every((row) => row.text.startsWith(WORD)),
      `the rows read ${JSON.stringify(before)} before the tamper`,
    );
    check(searchedBefore === 1, `the search found ${searchedBefore} titles before the reset`);
    check(standingStale === "stale", `the tampered stamp reads ${standingStale}, not stale`);
    check(
      staleRead === MISMATCH && staleWrite === MISMATCH && standingRefused === "stale",
      `before a reset began a hosted read answered ${staleRead}, a hosted write ${staleWrite}, and the standing was ${standingRefused}: not refused, nothing begun`,
    );
    check(
      detectSent.identities === (detectLate > 0 ? 2 : 1) && detectSent.resets === 1,
      `the device read its identity ${detectSent.identities} times and began ${detectSent.resets} resets after ${detectLate} late refusals, not once each and once more for the late ones`,
    );
    check(detected.length >= 2, `the reset ran in ${detected.length} slices, not several`);
    check(
      mixed.length === 0,
      `a hosted watch answered ${mixed.length} mixes of old and reset state`,
    );
    const resetAt = answered.findIndex((answer) => same(answer, after));
    check(
      resetAt >= 0 && answered.every((answer, at) => same(answer, at < resetAt ? before : after)),
      `the device answered ${JSON.stringify(answered)}: not the state before the reset, then the reset state`,
    );
    check(
      after.length === ROWS && after.every((row) => row.run === run && empty(row)),
      `after the reset the device read ${JSON.stringify(after)}`,
    );
    check(same(afterHosted, after), "the device and the deployment read the reset rows apart");
    check(searchedAfter === 0, `the search found ${searchedAfter} titles after the reset`);
    check(
      titles.length === 1 && titles[0]?.title === "",
      `the title reads ${JSON.stringify(titles)}`,
    );
    check(edited[0]?.text === "!", `a write after the reset left ${JSON.stringify(edited[0])}`);
    check(same(converged, edited), "a fresh device did not converge on the deployment");
    check(
      standingHeld === "stalled",
      `the held stamp with no slice reads ${standingHeld}, not stalled`,
    );
    check(queryCode === MISMATCH, `a hosted query during the reset answered ${queryCode}`);
    check(mutationCode === MISMATCH, `a hosted mutation during the reset answered ${mutationCode}`);
    check(
      heldSent.identities === (heldLate > 0 ? 2 : 1) && heldSent.resets === 2,
      `the reviving device read its identity ${heldSent.identities} times after ${heldLate} late refusals and sent ${heldSent.resets} resets, not one for the stalled answer and one for the running one`,
    );
    check(heldSlices.length >= 1, "no slice ran after the held reset was begun again");
    check(
      heldAfter.every(empty),
      `after the held reset the rows read ${JSON.stringify(heldAfter)}`,
    );
    check(
      standingSent.identities === 2,
      `the standing device read its identity ${standingSent.identities} times, not once on opening and once for the reset begun under it`,
    );
    check(
      standingRows.length === 1 && standingRows[0]?.text === WORD,
      `the standing device's write made during the reset left ${JSON.stringify(standingRows)}`,
    );

    const total = (slices: readonly Slice[]) =>
      slices.reduce(
        (sum, slice) => ({
          documentsRead: sum.documentsRead + slice.documentsRead,
          bytesRead: sum.bytesRead + slice.bytesRead,
          documentsWritten: sum.documentsWritten + slice.documentsWritten,
          bytesWritten: sum.bytesWritten + slice.bytesWritten,
          ms: sum.ms + slice.ms,
        }),
        { documentsRead: 0, bytesRead: 0, documentsWritten: 0, bytesWritten: 0, ms: 0 },
      );
    const row: Measured = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "reset",
      phase: "once",
      ops: detected.length,
      ms: resetMs,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      bulk: { rows: scale, chars: size },
      detect: {
        sent: detectSent,
        late: detectLate,
        refusalsSeen: seen.filter((answer) => answer === MISMATCH).length,
        answersSeen: seen.length,
        slices: detected,
        total: total(detected),
      },
      held: {
        sent: { identities: heldSent.identities, resets: heldSent.resets },
        late: heldLate,
        slices: heldSlices,
        total: total(heldSlices),
      },
      standing: { sent: { identities: standingSent.identities, resets: standingSent.resets } },
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check reset: ${JSON.stringify({ ...report, rows: undefined })}`);
    for (const failure of failures) console.error(`check reset: ${failure}`);
    const path = `${out}.backend.${scale}.reset.json`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Replaces the component's stamp, as an operator's `convex import` of its table does. */
  static async stamp(this: void, stamp: { wire: string; resetting: boolean }): Promise<void> {
    const { EMBEDDED_BENCH_PROJECT: project, EMBEDDED_BENCH_CONVEX: convex } = process.env;
    if (project === undefined || convex === undefined)
      throw new Error("the reset check needs EMBEDDED_BENCH_PROJECT and EMBEDDED_BENCH_CONVEX");
    const file = join(project, "contracts.jsonl");
    writeFileSync(file, `${JSON.stringify(stamp)}\n`);
    const args = ["import", "--component", "embedded", "--table", "contracts", "--replace", "-y"];
    await promisify(execFile)(convex, [...args, file], { cwd: project, env: process.env });
  }

  /** The code of a refusal, or what else was thrown. */
  static code(this: void, error: unknown): string {
    if (error instanceof ConvexError) return text(record(error.data)?.code) ?? String(error);
    return String(error);
  }

  /** Answers once the component's standing reads `current`, after it read anything else. */
  static current(this: void, live: ConvexClient): Promise<void> {
    return new Promise((resolve) => {
      let other = false;
      const stop = live.onUpdate(standing, {}, (answer) => {
        if (answer !== "current") other = true;
        else if (other) {
          stop();
          resolve();
        }
      });
    });
  }

  /** The deployment's rows of `run` once a sequenced edit has landed on the first one's text. */
  static landed(this: void, live: ConvexClient, run: string): Promise<Kinds[]> {
    return new Promise((resolve) => {
      const stop = live.onUpdate(rows, { run }, (answer: Kinds[]) => {
        if (answer[0]?.text !== "!") return;
        stop();
        resolve(answer);
      });
    });
  }

  /**
   * Every slice of the reset the function log holds from `since`: once a mutation called after
   * the last slice is in it, the log holds each slice before it.
   */
  static async slices(log: string, since: number, hosted: ConvexHttpClient): Promise<Slice[]> {
    const lines = (): Json[] =>
      (existsSync(log) ? readFileSync(log, "utf8").split("\n") : []).flatMap((line) => {
        try {
          const event = record(JSON.parse(line));
          return event?.kind === "Completion" && Number(event.timestamp) >= since ? [event] : [];
        } catch {
          return [];
        }
      });
    const marks = lines().filter((event) => event.identifier === "sequencer:mark").length;
    await hosted.mutation(mark, {});
    const marked = () =>
      lines().filter((event) => event.identifier === "sequencer:mark").length > marks;
    // The watch is armed before the log is read: a line written between a read and a later watch
    // wakes nothing, and nothing writes after the mark.
    await new Promise<void>((resolve) => {
      const watcher = watch(dirname(log), () => {
        if (!marked()) return;
        watcher.close();
        resolve();
      });
      if (!marked()) return;
      watcher.close();
      resolve();
    });
    return lines()
      .filter(
        (event) => event.componentPath === "embedded" && event.identifier === "contracts:step",
      )
      .map((event) => {
        const usage = record(event.usageStats) ?? {};
        return {
          documentsRead: Number(usage.databaseReadDocuments ?? 0),
          bytesRead: Number(usage.databaseReadBytes ?? 0),
          documentsWritten: Number(usage.databaseWriteDocuments ?? 0),
          bytesWritten: Number(usage.databaseWriteBytes ?? 0),
          ms: Math.round(Number(event.executionTime ?? 0) * 1000),
        };
      });
  }
}
