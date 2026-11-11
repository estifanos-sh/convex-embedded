import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import * as files from "./linear/local/files";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Unlisted } from "../../../docs/spec/fields/log.yaml";
import type { Written } from "../../../docs/spec/mutations/settlement.yaml";
import type { Held } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const flag = makeFunctionReference<"mutation">("notes:flag");
const pad = makeFunctionReference<"mutation">("notes:pad");
const move = makeFunctionReference<"mutation">("notes:move");
const list = makeFunctionReference<"query">("notes:rows");
const text = makeFunctionReference<"query">("notes:text");
const whole = makeFunctionReference<"query">("notes:whole");
const archive = makeFunctionReference<"query">("notes:archive");
const attach = makeFunctionReference<"mutation">("attachments:attach");
const attachments = makeFunctionReference<"query">("attachments:list");
const jot = makeFunctionReference<"mutation">("attachments:jot");
const renumber = makeFunctionReference<"mutation">("attachments:renumber");

/** The run's notes: `HEAVY` written slowly on the deployment, then `FAIL` refused there, then
 * the rest, which stay in the run. */
const HEAVY = 3;
const FAIL = 3;
const NOTES = HEAVY + FAIL + 2;
const MOVED = HEAVY + FAIL;
/** The `pad` rows a `heavy` edit reads on the deployment (`notes.ts`), so its push is slow. */
const PAD = 4000;
/**
 * The file a row names ahead of the writes: its replay waits for the upload, and the writes behind
 * it wait with it, pending but not in flight, so page writes land meanwhile.
 */
const FILE_BYTES = 32 * 1024 * 1024;
/** How long a read loop runs before it lets the event loop turn. */
const SPIN_MS = 2;

type Listed = { page: { _id: GenericId<"notes"> }[] };
type Attached = { n: number }[];

/**
 * The `held` product check: {@link Held} on one device (on the addon, in this
 * process), against the private backend `run.ts --venue backend` deployed the bench's
 * application to. The device's store is read directly and continually (`Replica.holds`), as
 * devtools reads it, so a row that leaves and comes back between two writes is seen.
 *
 * 1. `swap`: the device's watch of its run's notes stops while a watch of one note starts,
 *    as an application moving from a list to a detail does: the note never leaves the store.
 * 2. `pending`: offline, the device stores a file and names it in a row, then types into six
 *    notes (three through a handler the deployment runs slowly, three through one it refuses),
 *    the deployment moves those notes out of the run, and the device comes back online: its
 *    writes wait behind the file's upload, so its list's page drops the notes while they are
 *    pending and not in flight.
 *    Each stays held by its write, and the page write that drops it lets its writes go to run at
 *    head ({@link Unlisted}): the slow writes apply and keep every keystroke, each note is
 *    archived once as a `rejected` revision of what it showed, nothing else is archived, and once
 *    every held page has answered after the writes settled the moved notes leave the store while
 *    the notes still listed stay. Each applied keystroke's answer carries no row: the keystroke
 *    patched its note, which no answer carries ({@link Written}).
 * 3. `unmade`: offline, the device inserts a row its deployment's run does not make (`jot`), then
 *    renumbers every row of that run, the new one included, without naming it (`renumber`). Once
 *    the writes settle the row the run did not make has left the store, and the device's rows are
 *    the deployment's, renumbered.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.held.json` and exits 1 when red.
 */
export class HeldCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "held");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const away = `${run}-away`;
    stage = "seed";
    const hostedIds = (await hosted.mutation(seed, { run, count: NOTES })) as GenericId<"notes">[];
    await hosted.mutation(flag, { run: away });
    for (let from = 0; from < PAD; from += 500)
      await hosted.mutation(pad, { run: away, from, count: 500 });
    const page = { run, paginationOpts: { numItems: NOTES, cursor: null } };

    const device = new Replica(join(stores, `held-${run}.db`), url);
    await device.open(true);

    stage = "swap";
    const listed = await device.until<Listed>(list, page, (answer) => answer.page.length === NOTES);
    const ids = listed.page.map((note) => note._id);
    const control = ids[NOTES - 1]!;
    let detailed = false;
    const stopText = device.watch<unknown>(whole, { id: control }, (answer) => {
      if (answer !== null) detailed = true;
    });
    const swap = await HeldCheck.#spin(settleMs, () => detailed, [control], device);
    if (!detailed) failures.push(`swap: the note's text to show within ${settleMs} ms`);
    if (swap.left > 0)
      failures.push(
        `swap: the note was missing from the store in ${swap.left} of ${swap.reads} reads while one watch handed it to the next`,
      );

    stage = "pending";
    let shown = 0;
    const moved = ids.slice(0, MOVED);
    const stopList = device.watch<Listed>(list, page, (answer) => (shown = answer.page.length));
    await HeldCheck.#spin(settleMs, () => shown === NOTES, [], device);
    stopText();
    await device.idle();
    await device.close();
    await device.open(false);
    const file = await device.action(files.fileSalted, { bytes: FILE_BYTES, salt: run });
    await device.mutation(attach, { run, n: 0, file });
    for (const [at, id] of moved.entries())
      await device.mutation(edit, {
        id,
        pos: 1_000_000,
        remove: 0,
        text: at < HEAVY ? "H" : "F",
        mode: at < HEAVY ? "heavy" : "fail",
      });
    for (const id of hostedIds.slice(0, MOVED)) await hosted.mutation(move, { id, run: away });
    stopList();
    await device.close();
    await device.open(true);
    const stopAgain = device.watch<Listed>(list, page, () => {});
    // The device's writes replay in the order it made them, the file's row first, which waits
    // for the upload: while the deployment holds no such row, none of the notes' writes has
    // reached it, so a moved note that leaves the store then left while its write was pending.
    const reached = async () =>
      ((await hosted.query(attachments, { run })) as unknown[]).length > 0;
    const left = new Map<number, Promise<boolean>>();
    let reads = 0;
    const deadline = performance.now() + settleMs;
    while (performance.now() < deadline && left.size < MOVED) {
      const slice = performance.now() + SPIN_MS;
      while (performance.now() < slice)
        for (const [at, id] of moved.entries()) {
          reads += 1;
          if (!left.has(at) && !(await device.holds("notes", id))) left.set(at, reached());
        }
      await new Promise((resolve) => setImmediate(resolve));
    }
    const early = (await Promise.all(left.values())).filter((after) => !after).length;
    if (early > 0)
      failures.push(
        `pending: ${early} of ${MOVED} notes left the store while their writes were pending`,
      );
    if (left.size < MOVED)
      failures.push(
        `release: ${MOVED - left.size} moved notes still held ${settleMs} ms after the device came back`,
      );
    const idle = await Promise.race([
      device.idle().then(() => true),
      new Promise<false>((resolve) => setTimeout(() => resolve(false), settleMs)),
    ]);
    if (!idle)
      failures.push(
        `pending: the device to settle its writes within ${settleMs} ms${device.fault === undefined ? "" : `: ${device.fault}`}`,
      );
    const keystrokes = device.settled.filter(
      (settled) => String(settled.function).endsWith(":edit") && settled.outcome === "applied",
    );
    const carried = keystrokes.filter((settled) => settled.rows !== 0).length;
    if (keystrokes.length !== HEAVY)
      failures.push(`pending: ${keystrokes.length} of ${HEAVY} slow keystrokes settled applied`);
    if (carried > 0)
      failures.push(
        `pending: ${carried} applied keystrokes settled carrying the note they patched`,
      );
    // An applied keystroke renders on the deployment once its record is placed, which may follow
    // the device's settlement.
    const read = () =>
      Promise.all(
        hostedIds
          .slice(0, HEAVY)
          .map(async (id) => ((await hosted.query(text, { id })) as string | null) ?? ""),
      );
    let applied = await read();
    const placed = performance.now() + settleMs;
    while (applied.some((value) => !value.endsWith("H")) && performance.now() < placed) {
      await new Promise((resolve) => setTimeout(resolve, 200));
      applied = await read();
    }
    for (const [at, value] of applied.entries())
      if (!value.endsWith("H")) failures.push(`pending: slow note ${at} lost its keystroke`);
    for (const [at, id] of hostedIds.slice(HEAVY, MOVED).entries()) {
      const value = ((await hosted.query(text, { id })) as string | null) ?? "";
      if (value.includes("F")) failures.push(`pending: refused note ${at} applied its keystroke`);
    }
    const kept = (
      await Promise.all(ids.slice(MOVED).map((id) => device.holds("notes", id)))
    ).filter(Boolean).length;
    if (kept !== NOTES - MOVED)
      failures.push(`release: ${NOTES - MOVED - kept} notes the list still holds left the store`);
    stopAgain();

    stage = "archives";
    await device.close();
    await device.open(false);
    for (const [at, id] of moved.entries()) {
      const texts = (await device.query(archive, { id })) as string[];
      const typed = at < HEAVY ? "H" : "F";
      if (texts.length !== 1 || !texts[0]!.endsWith(typed))
        failures.push(
          `archives: ${at < HEAVY ? "applied" : "refused"} note ${at < HEAVY ? at : at - HEAVY} archived ${JSON.stringify(texts).slice(0, 200)}`,
        );
    }

    stage = "unmade";
    const jotted = `${run}-jot`;
    await hosted.mutation(flag, { run: jotted });
    for (const n of [0, 1]) await hosted.mutation(attach, { run: jotted, n });
    await device.close();
    await device.open(true);
    const ready = await HeldCheck.#within(
      settleMs,
      device.until<Attached>(attachments, { run: jotted }, (rows) => rows.length === 2),
    );
    if (ready === undefined) failures.push(`unmade: the run's rows to land within ${settleMs} ms`);
    await HeldCheck.#within(
      settleMs,
      device.idle().then(() => true),
    );
    await device.close();
    await device.open(false);
    const made = String(await device.mutation(jot, { run: jotted, n: 2 }));
    await device.mutation(renumber, { run: jotted, by: 10 });
    await device.close();
    await device.open(true);
    const stopJotted = device.watch<Attached>(attachments, { run: jotted }, () => {});
    if (
      (await HeldCheck.#within(
        settleMs,
        device.idle().then(() => true),
      )) === undefined
    )
      failures.push(
        `unmade: the device to settle its writes within ${settleMs} ms${device.fault === undefined ? "" : `: ${device.fault}`}`,
      );
    const expected = JSON.stringify([10, 11]);
    const numbers = (rows: Attached) => JSON.stringify(rows.map((row) => row.n));
    const deployed = numbers((await hosted.query(attachments, { run: jotted })) as Attached);
    if (deployed !== expected)
      failures.push(`unmade: the deployment holds ${deployed}, not ${expected}`);
    const renumbered = await HeldCheck.#within(
      settleMs,
      device.until<Attached>(attachments, { run: jotted }, (rows) => numbers(rows) === expected),
    );
    if (renumbered === undefined)
      failures.push(`unmade: the device's rows to read ${expected} within ${settleMs} ms`);
    const unmade = await device.holds("attachments", made);
    if (unmade) failures.push("unmade: the row the deployment's run did not make is still held");
    stopJotted();

    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "held",
      phase: "once",
      ops: MOVED,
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
        lost: applied.filter((value) => !value.endsWith("H")).length,
        intended: { heads: 0, rejected: FAIL },
        happened: { heads: 0, rejected: FAIL },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle, valuesMatch: failures.length === 0 }],
      },
      stats: {
        swap,
        pending: { reads, left: left.size, early, keystrokes: keystrokes.length, carried },
        unmade: { held: unmade },
      },
    };
    console.log(
      `held: swap ${swap.left}/${swap.reads} reads missing; pending ${early} of ${left.size} left early in ${reads} reads`,
    );
    for (const failure of failures) console.error(`held: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.held.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** `promise`'s value, or `undefined` once `ms` pass first. */
  static async #within<T>(this: void, ms: number, promise: Promise<T>): Promise<T | undefined> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<undefined>((resolve) => {
      timer = setTimeout(() => resolve(undefined), ms);
    });
    try {
      return await Promise.race([promise, timeout]);
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * Reads whether the store holds each of `rows` as often as it can, a few milliseconds at a time
   * between turns of the event loop, until `done` or `settleMs`, then as long again as it took,
   * so a row that leaves late is seen too; answers how many reads found one missing.
   */
  static async #spin(
    this: void,
    settleMs: number,
    done: () => boolean,
    rows: string[],
    device: Replica,
  ): Promise<{ reads: number; left: number }> {
    let reads = 0;
    let left = 0;
    const start = performance.now();
    let until = start + settleMs;
    let finished = false;
    while (performance.now() < until) {
      const slice = performance.now() + SPIN_MS;
      while (performance.now() < slice) {
        for (const id of rows) {
          reads += 1;
          if (!(await device.holds("notes", id))) left += 1;
        }
        if (rows.length === 0) break;
      }
      if (!finished && done()) {
        finished = true;
        until = Math.min(until, performance.now() + Math.max(200, performance.now() - start));
      }
      await new Promise((resolve) => setImmediate(resolve));
    }
    return { reads, left };
  }
}
