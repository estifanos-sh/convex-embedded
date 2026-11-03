import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId, Value } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ListedCheck } from "./listed";
import { Marks } from "./marks";
import { record } from "./runner/json.ts";
import type { Setting } from "./search";
import { Frames } from "./touched";
import type { Lazy } from "../../../docs/spec/fields/disclosure.yaml";
import type { Rerun } from "../../../docs/spec/storage/component/rendered.md";

const seed = makeFunctionReference<"mutation">("notes:seed");
const titled = makeFunctionReference<"query">("notes:titled");
const type = makeFunctionReference<"mutation">("notes:type");
const fence = makeFunctionReference<"mutation">("watch:seed");

const ROWS = 64;
const KEYSTROKES = 8;
const OBSERVERS = [1, 10] as const;

type Page = { page: { _id: string; plain: string }[]; isDone: boolean };

interface Round {
  readonly round: string;
  readonly pulls: number;
  readonly pages: number;
  readonly read: number;
  readonly answers: number;
}

interface Listed {
  readonly observers: number;
  readonly rows: number;
  readonly typed: number;
  readonly control: Round;
  readonly start: Round;
  readonly keystrokes: readonly Round[];
  readonly after: Round;
}

/**
 * The `lazy` check ({@link Lazy}, {@link Rerun}): observers hold a list of notes that reads each
 * note's plain text and never its rich body, and a hosted writer types into one body: after its
 * first keystroke, which starts the body, a keystroke runs no observer's page again, counted as
 * `embedded:pull` runs up to each observer's next write answered, beside rounds of those writes
 * alone.
 */
export class LazyCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const guard = setTimeout(() => {
      console.error(`lazy: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    if (out === undefined) {
      console.error("lazy: the check reads the function log beside its report");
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
    const lists: Listed[] = [];
    let fenced = 0;
    for (const count of OBSERVERS) {
      const list = `${run}:${count}`;
      stage = `seed ${count}`;
      const ids = (await hosted.mutation(seed, { run: list, count: ROWS })) as GenericId<"notes">[];
      const [target] = ids;
      if (target === undefined) throw new Error("lazy: the seed answered no note");
      const args: Record<string, Value> = {
        run: list,
        paginationOpts: { numItems: ROWS, cursor: null },
      };
      const devices: { device: Replica; frames: Frames; answers: { count: number } }[] = [];
      for (let at = 0; at < count; at += 1) {
        const frames = new Frames();
        const answers = { count: 0 };
        const device = new Replica(join(stores, `lazy-${run}`, `${count}-${at}.db`), url, {
          taps: {
            sent: (text) => frames.sent(text),
            received: (text) => {
              frames.received(text);
              answers.count += LazyCheck.updated(text);
            },
          },
        });
        stage = `open ${count}:${at}`;
        await device.open(true);
        device.watch(titled, args, () => {});
        await bounded(
          "the list to show every note",
          device.until<Page>(titled, args, (page) => page.page.length === ROWS),
        );
        await bounded(
          "the device to read idle",
          device.idle().then(() => true),
        );
        await bounded("every query the open asked to answer", frames.quiet());
        devices.push({ device, frames, answers });
      }
      const round = async (
        name: string,
        act: () => Promise<unknown>,
        answered = false,
      ): Promise<Round> => {
        stage = `${name} ${count}`;
        for (const { answers, frames } of devices) {
          answers.count = 0;
          frames.take();
        }
        const since = await marks.fence(hosted);
        await act();
        await Promise.all(
          devices.map(async ({ device, frames }) => {
            if (answered) {
              await bounded("the page's answer to be acknowledged", frames.settled());
              await bounded(
                "the device to read idle",
                device.idle().then(() => true),
              );
              await bounded("every query to answer", frames.quiet());
            }
            const sent = frames.mutations;
            await device.mutation(fence, {
              run: `${run}:fence`,
              count: 1,
              bytes: 1,
              from: fenced++,
            });
            await bounded("the fence to be answered past its push", frames.caught(sent));
          }),
        );
        const { pulls, pages, read } = await ListedCheck.runs(marks, since, hosted);
        return {
          round: name,
          pulls,
          pages,
          read,
          answers: devices.reduce((total, { answers }) => total + answers.count, 0),
        };
      };
      const control = await round("fences", async () => {});
      let body = "";
      const keystroke = async () => {
        body += "x";
        await hosted.mutation(type, { id: target, text: "x" });
      };
      const start = await round("start", keystroke, true);
      const keystrokes: Round[] = [];
      for (let at = 0; at < KEYSTROKES; at += 1)
        keystrokes.push(await round(`keystroke ${at + 1}`, keystroke));
      const after = await round("fences after", async () => {});
      for (const { device } of devices) await device.destroy();
      lists.push({
        observers: count,
        rows: ROWS,
        typed: body.length,
        control,
        start,
        keystrokes,
        after,
      });
      for (const each of keystrokes)
        if (each.pulls > 0)
          failures.push(
            `${each.round} beside ${count} observers ran embedded:pull ${each.pulls} times`,
          );
    }
    clearTimeout(guard);
    const most = (observers: number) =>
      Math.max(
        ...(lists.find((list) => list.observers === observers)?.keystrokes ?? []).map(
          (each) => each.pulls,
        ),
      );
    const [few, many] = OBSERVERS;
    const gate = {
      gate: "lazy: list reruns per keystroke in a field the list never reads",
      unit: "embedded:pull runs a keystroke",
      n: few,
      m: many,
      at: most(few),
      atM: most(many),
      bound: "0",
      pass: lists.length === OBSERVERS.length && most(few) <= 0 && most(many) <= 0,
    };
    for (const failure of failures) console.error(`lazy: ${failure}`);
    console.log(`gate ${JSON.stringify(gate)}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "lazy",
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
      check: { pass: failures.length === 0 && gate.pass, failures },
    };
    const path = `${out}.backend.${scale}.lazy.json`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, JSON.stringify(result, null, 2));
    console.log(JSON.stringify(lists));
    process.exit(result.check.pass ? 0 : 1);
  }

  static updated(this: void, text: string): number {
    const frame: unknown = JSON.parse(text);
    if (!record(frame) || frame.type !== "Transition" || !Array.isArray(frame.modifications))
      return 0;
    return frame.modifications.filter(
      (modification) => record(modification) && modification.type === "QueryUpdated",
    ).length;
  }
}
