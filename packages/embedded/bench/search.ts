import { fork } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ResetCheck } from "./reset";
import { Device } from "./device";
import { Verdict } from "./verdict";
import { Scores } from "./scores";
import { Versions } from "./versions";
import type { Counts, Ties } from "../../../docs/spec/search/hosted.yaml";
import type { One as OneRule } from "../../../docs/spec/search/versions.yaml";

const seed = makeFunctionReference<"mutation">("titles:seed");
const list = makeFunctionReference<"query">("titles:list");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");
const search = makeFunctionReference<"query">("titles:search");
const found = makeFunctionReference<"mutation">("titles:found");
const seedMany = makeFunctionReference<"mutation">("titles:seedMany");
const move = makeFunctionReference<"mutation">("titles:move");
const twice = makeFunctionReference<"mutation">("titles:twice");
const retitle = makeFunctionReference<"mutation">("titles:retitle");
const annotate = makeFunctionReference<"mutation">("titles:annotate");
const remove = makeFunctionReference<"mutation">("titles:remove");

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
/** Titles of the run's second filter value, which only the writer moves and deletes. */
const EXTRA = 8;
/** One text held by this many titles, which the writer edits in an order of its own: one score. */
const TIED = 24;
/**
 * A term this many titles hold, every one of them one score, past one page; small enough that the
 * devices' `list` of every title stays within a query's read limit.
 */
const BROAD = 30;
/** The rows a search of the tie group answers: fewer than the group holds. */
const TIE_LIMIT = 10;
/** The tie group's text as seeded; the writer types the same word after each. */
const TIE_TEXT = "tieword alpha";
/** The rows `titles:search` answers when asked no limit. */
const RESULTS = 25;

type Titled = { run: string; n: number; title: string };
/** One search of the check: a run, its query, and how many rows it answers. */
type Asked = { run: string; query: string; limit: number };
type Order =
  | { go: "type" }
  | { go: "settle" }
  | { go: "show" }
  | { go: "search"; queries: Asked[] }
  | { go: "write" }
  | { go: "close" };
type Report =
  | { done: "ready" }
  | { done: "typed"; local: number[]; errors: string[] }
  | { done: "settled"; idle: boolean; fault: string | undefined }
  | { done: "shown"; titles: string[] }
  | { done: "searched"; answers: string[]; errors: string[] }
  | {
      done: "wrote";
      moves: number;
      notes: number;
      removed: string[];
      searched: number;
      errors: string[];
    }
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
 * typist), and the device sends a push Convex rolled back again. Once every device's titles
 * equal the deployment's, each device runs a set of searches from its store alone (offline), and
 * the deployment runs them over the titles' search versions ({@link Counts}): a
 * device's ranking reads the index its field store keeps as the text moves, the deployment's
 * Convex's own index of the versions. Every device holds every title, so both rank over the same
 * rows. The searches include a group of 40 equal titles whose versions the writer rewrote in an
 * order of its own, asked 10, and a term 200 equal titles hold; the writer runs a mutation's
 * search while the devices type, and every search runs again as a mutation at rest. It passes
 * when every device went idle, holds the deployment's titles, and answers every search with the
 * deployment's rows in the deployment's order, but for rows of equal score from different terms
 * ({@link Ties}, counted apart), and every mutation's search answers as the query does.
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
    // Every title stays held, so one the writer moves out of the run's filter stays on the
    // device while it types into it.
    const holding = replica.watch<Titled[]>(list, {}, () => {});
    let held: { id: GenericId<"titles">; title: string }[] = [];
    const watching = replica.watch<{ id: GenericId<"titles">; title: string }[]>(
      ids,
      { run },
      (rows) => {
        held = rows;
      },
    );
    const stop = () => {
      watching();
      holding();
    };
    let unshow = () => {};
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
          await replica.idle();
          send({ done: "settled", idle: true, fault: undefined });
        } else if (order.go === "show") {
          unshow = replica.watch<Titled[]>(list, {}, (rows) =>
            send({ done: "shown", titles: SearchCheck.#titles(rows, run) }),
          );
        } else if (order.go === "search") {
          // From the store alone: the device's own index answers, never the deployment's.
          stop();
          unshow();
          await replica.close();
          await replica.open(false);
          const answers: string[] = [];
          const errors: string[] = [];
          for (const asked of order.queries) {
            try {
              answers.push(JSON.stringify(await replica.query(search, asked)));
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

  /**
   * The fourth process, the application's own writer on the deployment while the devices type:
   * it moves the devices' titles out of the run's filter and back, writes their plain `body`, and
   * moves the extra titles between two filter values and deletes half of them, as a typist's pace
   * allows. It types the tie group's text by two nested calls of one transaction ({@link OneRule}), and moves every title it moved out back into the run with its text
   * written again unchanged (a filter change alone versions the row) before it reports.
   */
  async writer(run: string): Promise<void> {
    process.on("disconnect", () => process.exit(1));
    const hosted = new ConvexHttpClient(this.setting.url);
    const send = (report: Report) => process.send!(report);
    const titles = async (of: string) =>
      ((await hosted.query(ids, { run: of })) as { id: GenericId<"titles"> }[]).map(({ id }) => id);
    const typed = await titles(run);
    const extra = new Map((await titles(`${run}x`)).map((id) => [id, `${run}x`]));
    const tied = await titles(`${run}t`);
    let random = 104_729;
    const pick = (bound: number) => {
      random = (random * 1103515245 + 12345) % 2147483648;
      return bound <= 0 ? 0 : random % (bound + 1);
    };
    const away = new Set<GenericId<"titles">>();
    const removed: string[] = [];
    const errors: string[] = [];
    let moves = 0;
    let notes = 0;
    let searched = 0;
    const write = async () => {
      // The tie group's versions, each written again in an order of the writer's own, so their
      // creation order is not their rows', by two nested calls of one transaction.
      for (const id of tied.map((id) => ({ id, at: pick(1_000_000) })).sort((a, b) => a.at - b.at))
        await hosted
          .mutation(twice, { id: id.id, pos: TIE_TEXT.length, text: " beta" })
          .catch((error: unknown) => errors.push(String(error).slice(0, 200)));
      for (let at = 0; at < this.setting.operations; at += 1) {
        await new Promise((resolve) => setTimeout(resolve, 30 + pick(60)));
        // A mutation's search while the devices type and the writer moves their titles.
        if (at % 5 === 0)
          try {
            await hosted.mutation(found, { run, query: WORDS[pick(WORDS.length - 1)]! });
            searched += 1;
          } catch (error) {
            errors.push(String(error).slice(0, 200));
          }
        const kind = pick(9);
        const left = [...extra.keys()];
        try {
          if (kind <= 3) {
            const id = typed[pick(typed.length - 1)]!;
            await hosted.mutation(move, { id, run: away.has(id) ? run : `${run}~` });
            if (away.has(id)) away.delete(id);
            else away.add(id);
            moves += 1;
          } else if (kind <= 5) {
            const all = [...typed, ...left];
            await hosted.mutation(annotate, { id: all[pick(all.length - 1)]!, body: `b${at}` });
            notes += 1;
          } else if (kind <= 7 || removed.length >= EXTRA / 2 || left.length === 0) {
            const id = left[pick(left.length - 1)];
            if (id === undefined) continue;
            const to = extra.get(id) === `${run}x` ? `${run}y` : `${run}x`;
            await hosted.mutation(move, { id, run: to });
            extra.set(id, to);
            moves += 1;
          } else {
            const id = left[pick(left.length - 1)]!;
            await hosted.mutation(remove, { id });
            extra.delete(id);
            removed.push(id);
          }
        } catch (error) {
          errors.push(String(error).slice(0, 200));
        }
      }
      // Moved back with the text written again unchanged: only the filter changes.
      for (const id of away) await hosted.mutation(retitle, { id, run });
      send({ done: "wrote", moves, notes, removed, searched, errors });
    };
    process.on("message", (order: Order) => {
      if (order.go === "write") void write();
      else if (order.go === "close") process.exit(0);
    });
    send({ done: "ready" });
  }

  /** Seeds the run's titles, drives the devices through the check, and reports its verdict. */
  async parent(script: string): Promise<void> {
    const { url, scale, operations, out, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "search");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    await ResetCheck.fresh();
    const hosted = new ConvexHttpClient(url);
    stage = "seed";
    for (let n = 0; n < TITLES; n += 1) {
      const words = [0, 1, 2].map((at) => WORDS[(n * 7 + at * 5) % WORDS.length]!);
      await hosted.mutation(seed, { run, n, title: words.join(" ") });
    }
    for (let n = 0; n < EXTRA; n += 1)
      await hosted.mutation(seed, { run: `${run}x`, n, title: `${WORDS[n]!} ${WORDS[n + 9]!}` });
    for (let n = 0; n < TIED; n += 1)
      await hosted.mutation(seed, { run: `${run}t`, n, title: TIE_TEXT });
    await hosted.mutation(seedMany, { run: `${run}b`, n: BROAD, title: "broad item" });
    const children = Array.from({ length: DEVICES }, (_, index) =>
      fork(script, [], {
        env: {
          ...process.env,
          EMBEDDED_CHECKS_DEVICE: String(index),
          EMBEDDED_CHECKS_RUN: run,
        },
      }),
    );
    const writer = fork(script, [], {
      env: { ...process.env, EMBEDDED_CHECKS_DEVICE: "writer", EMBEDDED_CHECKS_RUN: run },
    });
    const wrote: Report[] = [];
    let ended: () => void = () => {};
    writer.on("exit", (code) => {
      if (code !== 0) verdict.fail(`the writer exited ${code} at ${stage}`);
    });
    writer.on("message", (report: Report) => {
      if (report.done === "failed") verdict.fail(`the writer failed at ${stage}: ${report.error}`);
      wrote.push(report);
      ended();
    });
    const written = async <K extends Report["done"]>(done: K) => {
      for (;;) {
        const found = wrote.find(
          (report): report is Extract<Report, { done: K }> => report.done === done,
        );
        if (found !== undefined) return found;
        await new Promise<void>((wake) => (ended = wake));
      }
    };
    const reap = () => {
      for (const child of [...children, writer]) if (child.exitCode === null) child.kill();
    };
    process.on("exit", reap);
    const reports = children.map(() => [] as Report[]);
    const showing = new Map<number, string[]>();
    let target: string[] | undefined;
    let agree: () => void = () => {};
    const waiting: (() => void)[] = [];
    for (const [index, child] of children.entries()) {
      child.on("exit", (code) => {
        if (code !== 0) verdict.fail(`device ${index} exited ${code} at ${stage}`);
      });
      child.on("message", (report: Report) => {
        if (report.done === "failed")
          verdict.fail(`device ${index} failed at ${stage}: ${report.error}`);
        if (report.done === "shown") {
          showing.set(index, report.titles);
          agree();
          return;
        }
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
    await written("ready");
    stage = "type";
    const started = performance.now();
    send({ go: "type" });
    writer.send({ go: "write" });
    const typed = await all("typed");
    const writes = await written("wrote");
    stage = "settle";
    send({ go: "settle" });
    const settled = await all("settled");
    stage = "agree";
    const live = new ConvexClient(url);
    send({ go: "show" });
    const shown = await new Promise<string[][]>((resolve) => {
      agree = () => {
        if (target === undefined || showing.size < children.length) return;
        const there = JSON.stringify(target);
        const titles = children.map((_, index) => showing.get(index)!);
        if (titles.every((held) => JSON.stringify(held) === there)) resolve(titles);
      };
      live.onUpdate(list, {}, (rows) => {
        target = SearchCheck.#titles(rows as Titled[], run);
        agree();
      });
    });
    const converged = performance.now();
    stage = "rest";
    const removed = new Set(writes.removed);
    const titles = new Map<string, string>();
    for (const of of [run, `${run}x`, `${run}y`, `${run}t`, `${run}b`])
      for (const { id, title } of (await hosted.query(ids, { run: of })) as {
        id: string;
        title: string;
      }[])
        titles.set(id, title);
    const rest = await new Versions(live).rest(titles, [...titles.keys(), ...removed]);
    await live.close();
    const rested = performance.now();
    stage = "search";
    const queries: Asked[] = [
      ...[
        ...WORDS,
        ...WORDS.slice(0, 8).map((word) => word.slice(0, 2)),
        ...WORDS.slice(0, 8).map((word, at) => `${word} ${WORDS[(at + 9) % WORDS.length]!}`),
      ].map((query) => ({ run, query, limit: RESULTS })),
      { run: `${run}t`, query: "tieword", limit: TIE_LIMIT },
      { run: `${run}t`, query: "alpha beta", limit: RESULTS },
      { run: `${run}b`, query: "broad", limit: RESULTS },
      { run: `${run}b`, query: "item", limit: 1 },
    ];
    const expected: string[] = [];
    for (const asked of queries) expected.push(JSON.stringify(await hosted.query(search, asked)));
    // The same searches by a mutation, which reads the versions on a stale view.
    const mutated: string[] = [];
    for (const asked of queries) mutated.push(JSON.stringify(await hosted.mutation(found, asked)));
    const scores = new Scores(
      ((await hosted.query(list, {})) as Titled[]).map(({ title }) => title),
    );
    send({ go: "search", queries });
    const searched = await all("searched");
    stage = "close";
    send({ go: "close" });
    writer.send({ go: "close" });
    await all("closed");

    /** Whether two answers part only in the order of rows of equal score ({@link Ties}). */
    const tied = (asked: Asked, left: string | undefined, right: string | undefined) =>
      left !== undefined &&
      right !== undefined &&
      left !== "" &&
      scores.tied(asked.query, 1, JSON.parse(left), JSON.parse(right), asked.limit);
    const unmutated = queries.flatMap((asked, at) =>
      mutated[at] === expected[at] ? [] : [{ asked, mutation: mutated[at], query: expected[at] }],
    );
    const devices = searched.map((report, index) => {
      const differ = queries.flatMap((asked, at) =>
        report.answers[at] === expected[at]
          ? []
          : [{ asked, device: report.answers[at], deployment: expected[at] }],
      );
      const ties = differ.filter(({ asked, device, deployment }) =>
        tied(asked, device, deployment),
      );
      const parted = differ.filter((entry) => !ties.includes(entry));
      return {
        device: index,
        idle: settled[index]!.idle,
        fault: settled[index]!.fault,
        valuesMatch: JSON.stringify(shown[index]) === JSON.stringify(target),
        searches: queries.length,
        parted: parted.length,
        tied: ties.length,
        sample: parted.slice(0, 2),
        ties: ties.slice(0, 2),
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
      ...(writes.errors.length === 0
        ? []
        : [`the writer's writes failed ${writes.errors.length} times`]),
      ...(rest.wrong === 0
        ? []
        : [`${rest.wrong} of ${rest.live} live titles do not hold exactly their one version`]),
      ...(rest.leaked === 0 ? [] : [`${rest.leaked} deleted titles still hold a version`]),
      ...(rest.leakedMarks === 0
        ? []
        : [`${rest.leakedMarks} marks held past the versions at rest`]),
      ...(rest.leakedVersions === 0 ? [] : [`${rest.leakedVersions} versions held past one a row`]),
      ...(rest.duties === 0 ? [] : [`${rest.duties} settlements still owed at rest`]),
      ...(matches === 0 ? ["no search matched a title on the deployment"] : []),
      ...(unmutated.length === 0
        ? []
        : [`a mutation's search answered ${unmutated.length} of ${queries.length} otherwise`]),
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
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + rested) / 1000],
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
      searches: { queries: queries.length, matching: matches, mutation: unmutated.slice(0, 2) },
      writer: {
        moves: writes.moves,
        notes: writes.notes,
        removed: writes.removed,
        searched: writes.searched,
        errors: writes.errors.slice(0, 3),
      },
      versions: rest,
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
