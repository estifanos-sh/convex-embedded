import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Unplaced } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const flag = makeFunctionReference<"mutation">("notes:flag");
const get = makeFunctionReference<"query">("history:get");
const whole = makeFunctionReference<"query">("notes:whole");
const archive = makeFunctionReference<"query">("notes:archive");

const SIZES = [16, 160];
const LETTERS = "abcdefghijklmnopqrstuvwxyz";

interface Shape {
  text: string;
}

/** What one run of a size and a connection counted. */
interface Counted {
  keystrokes: number;
  onRow: number;
  plainOnRow: number;
  sameAsPlain: boolean;
  deviceAgrees: boolean;
  archived: number;
  rejected: number;
  heads: number;
  unclaimed: number;
  kept: number;
  cascade: number;
  idleMs: number;
}

/**
 * The `midrun` product check, {@link Unplaced}: a device types a run of keystrokes, one of which
 * throws on the deployment alone, and the rest are allowed. Plain Convex's next mutation does not
 * care that the last one threw, so what ends on the row is what the same calls leave through a
 * plain client: every other keystroke's text once. The rows built on the thrown one lose their
 * merge and never their text: each keystroke typed before the one it builds on settled is Head'ed,
 * and every archived revision is the thrown keystroke's or one such Head's.
 */
export class MidrunCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "midrun");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const within = async (done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      return false;
    };
    const cases: Record<string, Counted> = {};
    for (const size of SIZES) {
      for (const offline of [true, false]) {
        const name = `${offline ? "offline" : "online"} ${size}`;
        stage = name;
        const run = crypto.randomUUID().slice(0, 8);
        const [id, plainId] = (await hosted.mutation(seed, { run, count: 2 })) as [
          GenericId<"notes">,
          GenericId<"notes">,
        ];
        await hosted.mutation(edit, { id, pos: 0, remove: 0, text: "-" });
        await hosted.mutation(edit, { id: plainId, pos: 0, remove: 0, text: "-" });
        await hosted.mutation(flag, { run });
        const device = new Replica(join(stores, `thrown-${run}`, "store.db"), url);
        await device.open(true);
        await device.hold(whole, { id }, (note) => note !== null);
        let stop = () => {};
        await new Promise<void>((resolve) => {
          stop = device.watch<Shape | null>(get, { id }, (answer) => {
            if (answer?.text === "-") resolve();
          });
        });
        await device.mutation(edit, { id, pos: 1, remove: 0, text: "+" });
        await device.idle();
        const settledFrom = device.settled.length;
        const unclaimedFrom = device.unclaimed;
        const keptFrom = device.kept;
        const edits = () =>
          device.settled
            .slice(settledFrom)
            .map((event, at) => ({ event, claimed: device.claimed[settledFrom + at] ?? 0 }))
            .filter(({ event }) => event.function === "notes:edit");
        await hosted.mutation(edit, { id: plainId, pos: 1, remove: 0, text: "+" });
        if (offline) await device.online(false);
        const thrown = Math.floor(size / 3);
        for (let at = 0; at < size; at += 1) {
          const args = {
            pos: at + 2,
            remove: 0,
            text: LETTERS[at % LETTERS.length] as string,
            ...(at === thrown ? { mode: "fail" as const } : {}),
          };
          await device.mutation(edit, { id, ...args });
          await hosted.mutation(edit, { id: plainId, ...args }).catch((error: unknown) => {
            if (at !== thrown) throw error;
          });
        }
        const from = performance.now();
        if (offline) await device.online(true);
        const idled = await Promise.race([
          device.idle().then(() => true),
          new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
        ]);
        const idleMs = performance.now() - from;
        if (!idled) failures.push(`${name}: the device never went idle`);
        const expected = ((await hosted.query(get, { id: plainId })) as Shape).text;
        let there = "";
        let shown = "";
        const agrees = await within(async () => {
          there = ((await hosted.query(get, { id })) as Shape | null)?.text ?? "";
          shown = ((await device.query(get, { id })) as Shape | null)?.text ?? "";
          return there === expected && shown === expected;
        });
        const count = (text: string) => Array.from(text).length - 2;
        if (!agrees)
          failures.push(
            `${name}: the row holds ${count(there)} of plain's ${count(expected)} keystrokes, the device ${count(shown)}: ${there.slice(0, 80)} against ${expected.slice(0, 80)}, the device ${shown.slice(0, 80)}`,
          );
        const archived = ((await device.query(archive, { id })) as string[]).length;
        const settledEdits = edits();
        const rejected = settledEdits.filter(({ event }) => event.outcome === "rejected").length;
        const heads = settledEdits.filter(
          ({ event, claimed }) => event.outcome === "applied" && claimed > 0,
        ).length;
        const unclaimed = device.unclaimed - unclaimedFrom;
        const kept = device.kept - keptFrom;
        const cascade = size - thrown - 1;
        if (rejected !== 1)
          failures.push(
            `${name}: ${rejected} keystrokes settled rejected, not the thrown one alone`,
          );
        if (offline ? heads !== cascade : heads > cascade)
          failures.push(
            `${name}: ${heads} applied keystrokes kept a revision, against the ${cascade} typed after the thrown one${offline ? "" : " at most"}`,
          );
        if (unclaimed !== 0)
          failures.push(`${name}: ${unclaimed} revisions no settlement kept (flips)`);
        cases[name] = {
          keystrokes: size,
          onRow: count(there),
          plainOnRow: count(expected),
          sameAsPlain: there === expected,
          deviceAgrees: shown === there,
          archived,
          rejected,
          heads,
          unclaimed,
          kept,
          cascade,
          idleMs,
        };
        stop();
        await device.destroy();
      }
    }
    const ended = performance.now();
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "midrun",
      phase: "once",
      ops: Object.keys(cases).length,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const heads = Object.values(cases).reduce((sum, held) => sum + held.heads, 0);
    const records = Object.values(cases).reduce((sum, { keystrokes }) => sum + keystrokes, 0);
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: {
          heads: Object.values(cases).reduce((sum, { cascade }) => sum + cascade, 0),
          rejected: Object.keys(cases).length,
        },
        happened: {
          heads,
          rejected: Object.values(cases).reduce((sum, { rejected }) => sum + rejected, 0),
        },
        cascade: { count: heads, records, fraction: heads / records },
        devices: Object.values(cases).map(({ deviceAgrees }, device) => ({
          device,
          idle: true,
          valuesMatch: deviceAgrees,
        })),
      },
      thrown: cases,
    };
    for (const failure of failures) console.error(`midrun: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.midrun.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check midrun: ${JSON.stringify(report.check)} ${JSON.stringify(cases)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
