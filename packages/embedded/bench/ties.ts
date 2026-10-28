import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Order } from "../../../docs/spec/search/ranking.yaml";

const insert = makeFunctionReference<"mutation">("ties:insert");
const touch = makeFunctionReference<"mutation">("ties:touch");
const remove = makeFunctionReference<"mutation">("ties:remove");
const rows = makeFunctionReference<"query">("ties:rows");
const search = makeFunctionReference<"query">("ties:search");
const page = makeFunctionReference<"query">("ties:page");

/** Rows of one text, so of one score under every query: the probe's tie group. */
const TIED = 40;
/** Texts of close scores: two terms at different frequencies and lengths, some of equal facts. */
const CLOSE = [
  "apple pie",
  "pie apple",
  "apple pie pie",
  "apple apple pie",
  "apple pie with cream",
  "cream with pie apple",
  "apple",
  "pie",
  "apple tart crumble pie",
  "a pie of apple and pear",
  "apple pie apple pie",
  "pie apple pie apple",
];
/** Every this many rows, the authoring device inserts the row itself. */
const AUTHORED = 4;

type Held = { n: number; at: number };
/** One search of the check: what the query function takes, and the page size when paginated. */
type Asked = { name: string; query: string; tag?: string; limit: number; paged?: boolean };

const ASKED: Asked[] = [
  { name: "spelled", query: "apple", limit: 1024 },
  { name: "prefix", query: "appl", limit: 1024 },
  { name: "two terms", query: "apple pie", limit: 1024 },
  { name: "filtered", query: "apple", tag: "a", limit: 1024 },
  { name: "take 7", query: "apple", limit: 7 },
  { name: "paginate 7", query: "apple", limit: 7, paged: true },
  { name: "close", query: "pie apple", limit: 1024 },
  { name: "close prefix", query: "pi", limit: 1024 },
];

/**
 * The `ties` product check: {@link Order}. Three devices hold one run's rows of a plain
 * searched text, each received in another order: one replicating while the deployment writes them
 * in a shuffled order and offline for a stretch of them, so it takes those as one page; one that
 * writes every fourth row itself, so its rows carry the creation time the deployment gave them
 * only once they settle; and one opened after every write, which takes the rows whole. The
 * deployment then rewrites three rows unchanged and deletes three. Once every device holds the
 * deployment's rows and creation times, each searches its store alone (offline) with the probe's
 * queries (`arch/research/searchprobe`): a 40-row group of one text (one score) spelled, by
 * prefix, by two terms, filtered, taken 7 and paginated 7, and texts of close and equal scores.
 * It passes when every device answers every search with the deployment's rows in the deployment's
 * order: Convex orders equal scores newest creation first.
 */
export class TiesCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "ties");
    const guard = setTimeout(() => verdict.fail("the ties check stalled past its guard"), guardMs);
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const replica = (name: string) =>
      new Replica(join(stores, `ties-${run}-${name}`, "store.db"), url);
    const live = replica("live");
    const author = replica("author");
    const late = replica("late");
    await live.open(true);
    await author.open(true);
    const held = [live, author].map((device) => device.watch(rows, { run }, () => {}));

    const texts = [...Array.from({ length: TIED }, () => "apple pie"), ...CLOSE];
    let random = 7_919;
    const pick = (bound: number) => {
      random = (random * 1103515245 + 12345) % 2147483648;
      return random % bound;
    };
    const order = texts
      .map((text, n) => ({ n, text, at: pick(1_000_000) }))
      .sort((a, b) => a.at - b.at);
    for (const [at, { n, text }] of order.entries()) {
      if (at === Math.floor(order.length / 3)) await live.online(false);
      if (at === Math.floor((order.length * 2) / 3)) await live.online(true);
      const args = { run, n, text, tag: n % 2 === 0 ? "a" : "b" };
      if (n % AUTHORED === 0) {
        await author.mutation(insert, args);
        await author.idle();
      } else await hosted.mutation(insert, args);
    }
    for (const n of [3, 30, 50]) await hosted.mutation(touch, { run, n, text: texts[n]! });
    for (const n of [5, 31, 45]) await hosted.mutation(remove, { run, n });

    const target = TiesCheck.#sorted((await hosted.query(rows, { run })) as Held[]);
    await late.open(true);
    held.push(late.watch(rows, { run }, () => {}));
    const devices = [
      { name: "live", device: live },
      { name: "author", device: author },
      { name: "late", device: late },
    ];
    const landed = await Promise.all(
      devices.map(({ device }) =>
        Promise.race([
          device
            .until<Held[]>(rows, { run }, (answer) => TiesCheck.#sorted(answer) === target)
            .then(() => true),
          new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
        ]),
      ),
    );
    for (const stop of held) stop();

    const expected: string[] = [];
    for (const asked of ASKED)
      expected.push(
        JSON.stringify(
          await TiesCheck.#answer(asked, run, (reference, args) => hosted.query(reference, args)),
        ),
      );
    const reports = [];
    for (const [index, { name, device }] of devices.entries()) {
      const holds = TiesCheck.#sorted((await device.query(rows, { run })) as Held[]);
      // From the store alone: the device's own index answers, never the deployment's.
      await device.close();
      await device.open(false);
      const answers: string[] = [];
      const errors: string[] = [];
      for (const asked of ASKED)
        try {
          answers.push(
            JSON.stringify(
              await TiesCheck.#answer(asked, run, (reference, args) =>
                device.query(reference, args),
              ),
            ),
          );
        } catch (error) {
          answers.push("");
          errors.push(String(error).slice(0, 200));
        }
      await device.destroy();
      const differ = ASKED.flatMap((asked, at) =>
        answers[at] === expected[at]
          ? []
          : [{ search: asked.name, device: answers[at], deployment: expected[at] }],
      );
      reports.push({
        device: name,
        landed: landed[index]!,
        creationTimes: holds === target,
        searches: ASKED.length,
        differ: differ.length,
        sample: differ.slice(0, 2),
        errors,
      });
    }
    clearTimeout(guard);
    const failures = reports.flatMap((report) => [
      ...(report.landed ? [] : [`device ${report.device} never held the deployment's rows`]),
      ...(report.creationTimes
        ? []
        : [`device ${report.device} holds other creation times than the deployment`]),
      ...(report.differ === 0
        ? []
        : [
            `device ${report.device} answered ${report.differ} of ${report.searches} searches otherwise`,
          ]),
      ...(report.errors.length === 0
        ? []
        : [`device ${report.device} could not search: ${report.errors[0]}`]),
    ]);
    const report = {
      browser: "node",
      rows: [],
      scale,
      held: JSON.parse(target).length,
      devices: reports,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.ties.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(JSON.stringify(reports));
    if (failures.length > 0) {
      console.error(`check ties: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }

  /** The rows `asked` answers, by `n`: one take, or every page chained by its cursor. */
  static async #answer(
    asked: Asked,
    run: string,
    query: (
      reference: typeof search,
      args: Record<
        string,
        string | number | boolean | null | Record<string, number | string | null>
      >,
    ) => Promise<unknown>,
  ): Promise<number[]> {
    if (asked.paged !== true)
      return (await query(search, {
        run,
        query: asked.query,
        limit: asked.limit,
        ...(asked.tag === undefined ? {} : { tag: asked.tag }),
      })) as number[];
    const found: number[] = [];
    for (let cursor: string | null = null; ;) {
      const result = (await query(page, {
        run,
        query: asked.query,
        paginationOpts: { numItems: asked.limit, cursor },
      })) as { page: number[]; isDone: boolean; continueCursor: string };
      found.push(...result.page);
      if (result.isDone) return found;
      cursor = result.continueCursor;
    }
  }

  static #sorted(this: void, held: readonly Held[]): string {
    return JSON.stringify([...held].sort((a, b) => a.n - b.n));
  }
}
