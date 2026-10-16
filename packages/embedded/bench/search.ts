import { fork } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Device } from "./device";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("titles:seed");
const list = makeFunctionReference<"query">("titles:list");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");
const search = makeFunctionReference<"query">("titles:search");

const WORDS = [
  "sync",
  "cache",
  "layout",
  "crash",
  "button",
  "migration",
  "index",
  "query",
  "latency",
  "offline",
  "editor",
  "comment",
  "filter",
  "sidebar",
  "search",
  "import",
  "export",
  "billing",
  "webhook",
  "keyboard",
  "shortcut",
  "tooltip",
  "render",
  "scroll",
];
const DEVICES = 3;
const TITLES = 40;

type Titled = { run: string; n: number; title: string };
type Order =
  | { go: "type" }
  | { go: "settle" }
  | { go: "show" }
  | { go: "search"; queries: string[] }
  | { go: "close" };
type Report =
  | { done: "ready" }
  | { done: "typed"; local: number[]; errors: string[] }
  | { done: "settled"; idle: boolean; fault: string | undefined }
  | { done: "shown"; titles: string[] }
  | { done: "searched"; answers: string[]; errors: string[] }
  | { done: "closed" }
  | { done: "failed"; error: string };

/** Where a check runs and how far it goes, as `bench/checks.ts` reads it from the environment. */
export interface Setting {
  readonly url: string;
  readonly scale: number;
  readonly operations: number;
  readonly out: string | undefined;
  readonly stores: string;
  readonly settleMs: number;
  readonly guardMs: number;
}

/**
 * The `search` product check: three devices, each a process of its own on the addon, edit the
 * words of a run's titles (`linear/convex/titles.ts`), a collaborative text a search index names,
 * at random places, concurrently, each an edit every 30–90 ms (about 16 a second, as fast as a
 * typist): the batch writes each searched row, so a push reading one races it, and the device
 * sends a push Convex rolled back again. Once every device's titles equal the deployment's, each device
 * runs a set of searches from its store alone (offline), and the deployment runs them over the
 * copy its sequencer wrote into each row: a device's ranking reads the index its field store keeps
 * as the text moves, the deployment's Convex's own index. Every device holds every title, so both
 * rank over the same rows. It passes when every device went idle, holds the deployment's titles,
 * and answers every search with the deployment's rows in the deployment's order.
 */
export class SearchCheck {
  constructor(private readonly setting: Setting) {}

  /** One device's process: holds every title, edits on `type`, and answers each order. */
  async device(index: number, run: string): Promise<void> {
    process.on("disconnect", () => process.exit(1));
    const { url, stores, operations, settleMs } = this.setting;
    const replica = new Replica(join(stores, `search-${run}-d${index}`, "store.db"), url);
    const send = (report: Report) => process.send!(report);
    const me = new Device(replica, settleMs);
    me.watch();
    await replica.open(true);
    await me.within(
      () => "the run's titles to land",
      replica.until<Titled[]>(
        list,
        {},
        (rows) => rows.filter((row) => row.run === run).length === TITLES,
      ),
    );
    let held: { id: GenericId<"titles">; title: string }[] = [];
    const stop = replica.watch<{ id: GenericId<"titles">; title: string }[]>(
      ids,
      { run },
      (rows) => {
        held = rows;
      },
    );
    let random = 11 + index * 7919;
    const pick = (bound: number) => {
      random = (random * 1103515245 + 12345) % 2147483648;
      return bound <= 0 ? 0 : random % (bound + 1);
    };
    const type = async () => {
      const local: number[] = [];
      const errors: string[] = [];
      const typed: Promise<void>[] = [];
      for (let at = 0; at < operations; at += 1) {
        await new Promise((resolve) => setTimeout(resolve, 30 + pick(60)));
        const row = held[pick(held.length - 1)];
        if (row === undefined) continue;
        const chars = Array.from(row.title);
        const starts = [0, ...chars.flatMap((ch, at) => (ch === " " ? [at + 1] : []))];
        const word = WORDS[pick(WORDS.length - 1)]!;
        // A word removed with the space before it, or one typed after a word ends.
        const change =
          starts.length > 1 && pick(2) === 0
            ? (() => {
                const which = 1 + pick(starts.length - 2);
                const from = starts[which]! - 1;
                const to = starts[which + 1] === undefined ? chars.length : starts[which + 1]! - 1;
                return { pos: from, remove: to - from, text: "" };
              })()
            : (() => {
                const which = pick(starts.length - 1);
                const end = starts[which + 1] === undefined ? chars.length : starts[which + 1]! - 1;
                return { pos: end, remove: 0, text: ` ${word}` };
              })();
        const arrived = performance.now();
        typed.push(
          replica.mutation(edit, { id: row.id, ...change }).then(
            () => {
              local.push(performance.now() - arrived);
            },
            (error: unknown) => {
              errors.push(String(error).slice(0, 200));
            },
          ),
        );
      }
      await Promise.all(typed);
      send({ done: "typed", local, errors });
    };
    process.on("message", (order: Order) => {
      void (async () => {
        if (order.go === "type") await type();
        else if (order.go === "settle") {
          const idle = await Promise.race([
            replica.idle().then(() => true),
            new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
          ]);
          send({ done: "settled", idle, fault: idle ? undefined : me.reason });
        } else if (order.go === "show") {
          const rows = (await replica.query(list, {})) as Titled[];
          send({ done: "shown", titles: SearchCheck.#titles(rows, run) });
        } else if (order.go === "search") {
          // From the store alone: the device's own index answers, never the deployment's.
          stop();
          await replica.close();
          await replica.open(false);
          const answers: string[] = [];
          const errors: string[] = [];
          for (const query of order.queries) {
            try {
              answers.push(JSON.stringify(await replica.query(search, { run, query })));
            } catch (error) {
              answers.push("");
              errors.push(String(error).slice(0, 200));
            }
          }
          send({ done: "searched", answers, errors });
        } else {
          await replica.destroy();
          send({ done: "closed" });
          process.exit(0);
        }
      })();
    });
    send({ done: "ready" });
  }

  /** Seeds the run's titles, drives the devices through the check, and reports its verdict. */
  async parent(script: string): Promise<void> {
    const { url, scale, operations, out, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "search");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    stage = "seed";
    for (let n = 0; n < TITLES; n += 1) {
      const words = [0, 1, 2].map((at) => WORDS[(n * 7 + at * 5) % WORDS.length]!);
      await hosted.mutation(seed, { run, n, title: words.join(" ") });
    }
    const children = Array.from({ length: DEVICES }, (_, index) =>
      fork(script, [], {
        env: {
          ...process.env,
          EMBEDDED_CHECKS_DEVICE: String(index),
          EMBEDDED_CHECKS_RUN: run,
        },
      }),
    );
    const reap = () => {
      for (const child of children) if (child.exitCode === null) child.kill();
    };
    process.on("exit", reap);
    const reports = children.map(() => [] as Report[]);
    const waiting: (() => void)[] = [];
    for (const [index, child] of children.entries()) {
      child.on("exit", (code) => {
        if (code !== 0) verdict.fail(`device ${index} exited ${code} at ${stage}`);
      });
      child.on("message", (report: Report) => {
        if (report.done === "failed")
          verdict.fail(`device ${index} failed at ${stage}: ${report.error}`);
        reports[index]!.push(report);
        for (const wake of waiting.splice(0)) wake();
      });
    }
    /** Each device's next report of kind `done`, taken from what it sent. */
    const all = async <K extends Report["done"]>(
      done: K,
    ): Promise<Extract<Report, { done: K }>[]> => {
      for (;;) {
        const found = reports.map((held) => held.findIndex((report) => report.done === done));
        if (found.every((at) => at >= 0))
          return found.map((at, index) => reports[index]!.splice(at, 1)[0]) as Extract<
            Report,
            { done: K }
          >[];
        await new Promise<void>((wake) => waiting.push(wake));
      }
    };
    const send = (order: Order) => {
      for (const child of children) child.send(order);
    };
    stage = "open";
    await all("ready");
    stage = "type";
    const started = performance.now();
    send({ go: "type" });
    const typed = await all("typed");
    stage = "settle";
    send({ go: "settle" });
    const settled = await all("settled");
    stage = "agree";
    const deadline = performance.now() + settleMs;
    let target: string[] = [];
    let shown: string[][] = [];
    let agreed = false;
    while (!agreed && performance.now() < deadline) {
      target = SearchCheck.#titles((await hosted.query(list, {})) as Titled[], run);
      send({ go: "show" });
      shown = (await all("shown")).map((report) => report.titles);
      agreed = shown.every((titles) => JSON.stringify(titles) === JSON.stringify(target));
      if (!agreed) await new Promise((resolve) => setTimeout(resolve, 500));
    }
    const converged = performance.now();
    stage = "search";
    const queries = [
      ...WORDS,
      ...WORDS.slice(0, 8).map((word) => word.slice(0, 2)),
      ...WORDS.slice(0, 8).map((word, at) => `${word} ${WORDS[(at + 9) % WORDS.length]!}`),
    ];
    const expected: string[] = [];
    for (const query of queries)
      expected.push(JSON.stringify(await hosted.query(search, { run, query })));
    send({ go: "search", queries });
    const searched = await all("searched");
    stage = "close";
    send({ go: "close" });
    await all("closed");

    const devices = searched.map((report, index) => {
      const parted = queries.flatMap((query, at) =>
        report.answers[at] === expected[at]
          ? []
          : [{ query, device: report.answers[at], deployment: expected[at] }],
      );
      return {
        device: index,
        idle: settled[index]!.idle,
        fault: settled[index]!.fault,
        valuesMatch: JSON.stringify(shown[index]) === JSON.stringify(target),
        searches: queries.length,
        parted: parted.length,
        sample: parted.slice(0, 2),
        errors: [...typed[index]!.errors, ...report.errors].slice(0, 3),
        localErrors: typed[index]!.errors.length,
        readErrors: report.errors.length,
      };
    });
    const matches = expected.filter((answer) => answer !== "[]").length;
    const failures = [
      ...devices.flatMap((device) => [
        ...(device.idle
          ? []
          : [
              `device ${device.device} never went idle${device.fault === undefined ? "" : `: ${device.fault}`}`,
            ]),
        ...(device.valuesMatch
          ? []
          : [`device ${device.device}'s titles part from the deployment's`]),
        ...(device.parted === 0
          ? []
          : [
              `device ${device.device} answered ${device.parted} of ${queries.length} searches otherwise`,
            ]),
        ...(device.localErrors === 0
          ? []
          : [`device ${device.device}'s own run failed ${device.localErrors} edits`]),
        // A device that held no title to edit typed nothing, and checked nothing.
        ...(typed[device.device]!.local.length === 0
          ? [`device ${device.device} committed no edit`]
          : []),
        ...(device.readErrors === 0
          ? []
          : [`device ${device.device} could not search what it holds`]),
      ]),
      ...(agreed ? [] : ["the devices never agreed with the deployment"]),
      ...(matches === 0 ? ["no search matched a title on the deployment"] : []),
    ];
    const records = typed.reduce((sum, report) => sum + report.local.length, 0);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "search",
      phase: "once",
      ops: operations * DEVICES,
      ms: converged - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [
        (performance.timeOrigin + started) / 1000,
        (performance.timeOrigin + converged) / 1000,
      ],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records, fraction: 0 },
        devices,
      },
      searches: { queries: queries.length, matching: matches },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.search.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check search: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** The titles of `run`, by `n`. */
  static #titles(this: void, rows: readonly Titled[], run: string): string[] {
    return rows
      .filter((row) => row.run === run)
      .sort((left, right) => left.n - right.n)
      .map((row) => row.title);
  }
}
