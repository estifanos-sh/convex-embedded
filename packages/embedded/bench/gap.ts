import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Wire } from "./linear/wire";
import { Marks } from "./marks";
import { record } from "./runner/json.ts";
import type { Setting } from "./search";
import { Frames } from "./touched";
import type { Lazy } from "../../../docs/spec/fields/disclosure.yaml";
import type { Holds, OwnWrites } from "../../../docs/spec/queries/watches.yaml";
import type { CatchUp, Cost, Stateless, Watch } from "../../../docs/spec/sync/pages.yaml";
import type { Ahead, Snapshot } from "../../../docs/spec/fields/feeds.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const titled = makeFunctionReference<"query">("notes:titled");
const set = makeFunctionReference<"mutation">("notes:set");
const ids = makeFunctionReference<"query">("notes:ids");
const heads = makeFunctionReference<"query">("watch:heads");
const paged = makeFunctionReference<"query">("watch:paged");
const strings = makeFunctionReference<"mutation">("watch:seed");
const keyed = makeFunctionReference<"mutation">("notes:keyed");

const SMALL = 64;
const LARGE = 640;
const PAGE = 64;
const ROUNDS = 20;

type Page = {
  page: { _id: string; plain: string }[];
  isDone: boolean;
  continueCursor: string;
};
type Args = Record<string, Value>;
type Side = "ours" | "plain";

const MEASURES = [
  ["own edit shown on the writer", "ms"],
  ["own edit: bytes received before it shows", "bytes"],
  ["mutation call returns", "ms"],
  ["edit shown on a second device", "ms"],
  ["edit: deployment runs (two devices hold the list)", "runs"],
  ["edit: documents the deployment reads", "documents"],
  [`reopen of ${SMALL} rows: cold start to the rows shown`, "ms"],
  [`reopen of ${SMALL} rows: cold start to the changed row shown`, "ms"],
  [`reopen of ${SMALL} rows: bytes received before the rows show`, "bytes"],
  [`reopen of ${SMALL} rows: deployment runs until idle`, "runs"],
  [`reopen of ${SMALL} rows: documents read until idle`, "documents"],
  [`reopen of ${LARGE} rows: cold start to the rows shown`, "ms"],
  [`reopen of ${LARGE} rows: cold start to the changed row shown`, "ms"],
  [`reopen of ${LARGE} rows: bytes received before the rows show`, "bytes"],
  [`reopen of ${LARGE} rows: deployment runs until idle`, "runs"],
  [`reopen of ${LARGE} rows: documents read until idle`, "documents"],
  [`later page of ${LARGE} plain-field rows, ${PAGE} a page: asked to shown`, "ms"],
  [`whole ${LARGE} plain-field rows, ${PAGE} a page: cold start to the last page shown`, "ms"],
  [`whole ${LARGE} plain-field rows, ${PAGE} a page: deployment runs`, "runs"],
  [`whole ${LARGE} plain-field rows, ${PAGE} a page: documents read`, "documents"],
  [`whole ${LARGE} plain-field rows, ${PAGE} a page: answers from Convex's cache`, "runs"],
  [`read while offline: ${SMALL} rows`, "ms"],
  [`one-row change to ${SMALL} held rows: bytes received`, "bytes"],
  [`one-row change to ${LARGE} held rows: bytes received`, "bytes"],
  [`one-row change to ${SMALL} held rows: deployment runs`, "runs"],
  [`one-row change to ${LARGE} held rows: deployment runs`, "runs"],
  [`one-row change to ${SMALL} held rows: documents read`, "documents"],
  [`one-row change to ${LARGE} held rows: documents read`, "documents"],
  [`steady change to ${SMALL} held rows: shown`, "ms"],
  [`steady change to ${LARGE} held rows: shown`, "ms"],
  [`steady change to ${SMALL} held rows: bytes received`, "bytes"],
  [`steady change to ${LARGE} held rows: bytes received`, "bytes"],
  [`steady change to ${SMALL} held rows: deployment runs`, "runs"],
  [`steady change to ${LARGE} held rows: deployment runs`, "runs"],
  [`steady change to ${SMALL} held rows: documents read`, "documents"],
  [`steady change to ${LARGE} held rows: documents read`, "documents"],
  [`rich-text keystroke beside ${SMALL} held rows: list reruns`, "runs"],
  [`rich-text keystroke beside ${SMALL} held rows: documents read`, "documents"],
  [`string-field keystroke beside ${SMALL} held rows: list reruns`, "runs"],
  [`string-field keystroke beside ${SMALL} held rows: documents read`, "documents"],
] as const;

type Measure = (typeof MEASURES)[number][0];

/** What one function's runs over a measure cost the deployment, summed over the rounds. */
type Spent = { runs: number; documents: number; ms: number };

class Samples {
  readonly #values = new Map<string, number[]>();
  readonly #by = new Map<string, Record<string, Spent>>();

  add(measure: Measure, side: Side, value: number): void {
    const key = `${measure}|${side}`;
    this.#values.set(key, [...(this.#values.get(key) ?? []), value]);
  }

  count(measure: Measure, side: Side): number {
    return this.#values.get(`${measure}|${side}`)?.length ?? 0;
  }

  median(measure: Measure, side: Side): number | undefined {
    const sorted = [...(this.#values.get(`${measure}|${side}`) ?? [])].sort((a, b) => a - b);
    const middle = Math.floor(sorted.length / 2);
    const high = sorted[middle];
    const low = sorted[middle - 1];
    if (high === undefined) return undefined;
    return sorted.length % 2 === 1 || low === undefined ? high : (low + high) / 2;
  }

  raw(): { values: Record<string, number[]>; by: Record<string, Record<string, Spent>> } {
    return { values: Object.fromEntries(this.#values), by: Object.fromEntries(this.#by) };
  }

  tally(measure: Measure, side: Side, by: Record<string, Spent>): void {
    const key = `${measure}|${side}`;
    const total = this.#by.get(key) ?? {};
    for (const [identifier, spent] of Object.entries(by)) {
      const held = total[identifier] ?? { runs: 0, documents: 0, ms: 0 };
      total[identifier] = {
        runs: held.runs + spent.runs,
        documents: held.documents + spent.documents,
        ms: held.ms + spent.ms,
      };
    }
    this.#by.set(key, total);
  }
}

class Device {
  readonly wire = new Wire();
  readonly frames = new Frames();
  readonly replica: Replica;
  first: Page | undefined;
  flashes = 0;

  constructor(
    path: string,
    url: string,
    private readonly args: Args,
    private readonly query: typeof titled = titled,
  ) {
    this.replica = new Replica(path, url, {
      taps: {
        sent: (text) => {
          this.wire.taps.sent(text);
          this.frames.sent(text);
        },
        received: (text) => {
          this.wire.taps.received(text);
          this.frames.received(text);
        },
      },
    });
  }

  async hold(rows: number): Promise<void> {
    await this.replica.open(true);
    this.watch();
    await this.replica.until<Page>(this.query, this.args, (page) => page.page.length === rows);
    await this.settle();
  }

  /** Watches its list, keeping the first answer and counting each return to loading after one. */
  watch(): void {
    this.replica.watch<Page>(
      this.query,
      this.args,
      (page) => {
        this.first ??= page;
      },
      undefined,
      () => {
        if (this.first !== undefined) this.flashes += 1;
      },
    );
  }

  async settle(): Promise<void> {
    await this.replica.idle();
    await this.frames.quiet();
  }

  async shows(id: string, plain: string, from: number): Promise<{ ms: number; bytes: number }> {
    await this.replica.until<Page>(titled, this.args, (page) =>
      page.page.some((row) => row._id === id && row.plain === plain),
    );
    return { ms: performance.now() - from, bytes: this.wire.received };
  }

  mutation(reference: typeof set, args: Args): Promise<unknown> {
    return this.replica.mutation(reference, args);
  }

  page(args: Args, reached: (page: Page) => boolean): Promise<Page> {
    return this.replica.hold<Page>(this.query, args, reached);
  }
}

class Client {
  readonly wire = new Wire();
  readonly #client: ConvexClient;
  readonly #waiting = new Set<() => void>();
  #page: Page | undefined;

  constructor(
    url: string,
    private readonly args: Args,
    private readonly query: typeof titled = titled,
  ) {
    this.#client = new ConvexClient(url, { webSocketConstructor: this.wire.socket(() => {}) });
  }

  async hold(rows: number): Promise<void> {
    this.#client.onUpdate(this.query, this.args, (page: Page) => {
      this.#page = page;
      for (const check of this.#waiting) check();
    });
    await this.until((page) => page.page.length === rows);
  }

  until(reached: (page: Page) => boolean): Promise<Page> {
    return new Promise((resolve) => {
      const check = () => {
        if (this.#page === undefined || !reached(this.#page)) return;
        this.#waiting.delete(check);
        resolve(this.#page);
      };
      this.#waiting.add(check);
      check();
    });
  }

  async shows(id: string, plain: string, from: number): Promise<{ ms: number; bytes: number }> {
    await this.until((page) => page.page.some((row) => row._id === id && row.plain === plain));
    return { ms: performance.now() - from, bytes: this.wire.received };
  }

  mutation(reference: typeof set, args: Args): Promise<unknown> {
    return this.#client.mutation(reference, args);
  }

  page(args: Args, reached: (page: Page) => boolean): Promise<Page> {
    return new Promise((resolve) => {
      this.#client.onUpdate(this.query, args, (page: Page) => {
        if (reached(page)) resolve(page);
      });
    });
  }

  close(): Promise<void> {
    return this.#client.close();
  }
}

class Work {
  constructor(
    private readonly marks: Marks,
    private readonly hosted: ConvexHttpClient,
  ) {}

  mark(): Promise<number> {
    return this.marks.fence(this.hosted);
  }

  async flushed(since: number, written: string, rerun: string): Promise<number> {
    const flush = () => {
      const lines = this.marks.lines(since).filter((event) => event.componentPath == null);
      const write = lines.find((event) => event.identifier === written);
      if (write === undefined) return undefined;
      const at = Number(write.timestamp);
      return lines.some((event) => event.identifier === rerun && Number(event.timestamp) > at)
        ? at
        : undefined;
    };
    let at = flush();
    while (at === undefined) {
      await this.marks.fence(this.hosted);
      at = flush();
    }
    return at;
  }

  async since(
    since: number,
    only?: readonly string[],
    scheduled = false,
  ): Promise<{ runs: number; documents: number; cached: number; by: Record<string, Spent> }> {
    await this.marks.fence(this.hosted);
    const answered = this.marks
      .lines(since)
      .filter(
        (event) =>
          (scheduled || event.componentPath == null) &&
          event.identifier !== "sequencer:mark" &&
          event.error == null &&
          (only === undefined || only.includes(String(event.identifier))),
      );
    const events = answered.filter((event) => event.cachedResult !== true);
    const by: Record<string, Spent> = {};
    let documents = 0;
    for (const event of events) {
      const read = Number(
        record(event.usageStats) ? (event.usageStats.databaseReadDocuments ?? 0) : 0,
      );
      const path = event.componentPath;
      const identifier =
        typeof path === "string" ? `${path}/${String(event.identifier)}` : String(event.identifier);
      const held = by[identifier] ?? { runs: 0, documents: 0, ms: 0 };
      by[identifier] = {
        runs: held.runs + 1,
        documents: held.documents + read,
        ms: held.ms + 1000 * Number(event.executionTime ?? 0),
      };
      documents += read;
    }
    return { runs: events.length, documents, cached: answered.length - events.length, by };
  }
}

/**
 * The `gap` check ({@link OwnWrites}, {@link Cost}, {@link Lazy}, {@link Ahead}, {@link Holds},
 * {@link Stateless}):
 * what a device does beside plain Convex's own client on the same backend, each measure in `ROUNDS`
 * interleaved rounds on the client's clock and in counted work, medians reported. The notes app has
 * no optimistic update, so plain Convex's own edit is its mutation's round trip.
 */
export class GapCheck {
  /** {@link Cost}: the mutation. */
  private static readonly MUTATION = 1;

  /** {@link Cost}: the run again of the `rows` read the one page a viewer holds. */
  private static readonly ROWS = 1;

  /** {@link Watch}: the `rows` read held again naming the row the change wrote. */
  private static readonly AGAIN = 1;

  /** {@link Snapshot} */
  private static readonly OPEN = 1;

  static readonly CHANGE_RUNS = GapCheck.MUTATION + GapCheck.ROWS + GapCheck.AGAIN + GapCheck.OPEN;

  /** {@link CatchUp}: what a change made while the store was closed costs, its mutation aside. */
  static readonly REOPEN_RUNS = GapCheck.ROWS + GapCheck.AGAIN + GapCheck.OPEN;

  /** {@link Stateless}: the later pages a whole-list open asks, each one Convex's cached run. */
  private static readonly LATER = LARGE / PAGE - 1;

  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const guard = setTimeout(() => {
      console.error(`gap: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    if (out === undefined) {
      console.error("gap: the check reads the function log beside its report");
      process.exit(1);
    }
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const work = new Work(new Marks(`${out}.backend.functions.jsonl`), hosted);
    const bounded = async <T>(what: string, waited: Promise<T>): Promise<T> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<never>((_, reject) => {
        timer = setTimeout(
          () => reject(new Error(`${stage}: ${what} within ${settleMs} ms`)),
          settleMs,
        );
      });
      try {
        return await Promise.race([waited, late]);
      } finally {
        clearTimeout(timer);
      }
    };
    const samples = new Samples();
    const seeded = async (name: string, side: Side, rows: number) => {
      stage = `seed ${name} ${side}`;
      const of = `${run}:${name}:${side}`;
      const made = await hosted.mutation(seed, { run: of, count: rows });
      return {
        args: { run: of, paginationOpts: { numItems: rows, cursor: null } },
        ids: Array.isArray(made) ? made.map(String) : [],
      };
    };
    const lists = async (name: string, rows: number) => ({
      ours: await seeded(name, "ours", rows),
      plain: await seeded(name, "plain", rows),
    });
    const small = await lists("small", SMALL);
    const solo = await lists("solo", SMALL);
    const typed = await seeded("typed", "ours", SMALL);
    const text = async (side: Side) => {
      const of = `${run}:strings:${side}`;
      await hosted.mutation(strings, { run: of, count: SMALL, bytes: 40 });
      return { run: of, args: { run: of, paginationOpts: { numItems: SMALL, cursor: null } } };
    };
    const written = { ours: await text("ours"), plain: await text("plain") };
    const listed = async (side: Side) => {
      const of = `${run}:listed:${side}`;
      await hosted.mutation(strings, { run: of, count: LARGE, bytes: 40 });
      return { run: of, args: { run: of, paginationOpts: { numItems: PAGE, cursor: null } } };
    };
    const plainList = { ours: await listed("ours"), plain: await listed("plain") };
    const large = await lists("large", LARGE);
    const path = (name: string) => join(stores, `gap-${run}`, `${name}.db`);
    const writer = new Device(path("writer"), url, small.ours.args);
    const observer = new Device(path("observer"), url, small.ours.args);
    const narrow = new Device(path("narrow"), url, solo.ours.args);
    const wide = new Device(path("wide"), url, large.ours.args);
    const reopened = new Device(path("reopen"), url, small.ours.args);
    const reopenedWide = new Device(path("reopen-wide"), url, large.ours.args);
    const plainWriter = new Client(url, small.plain.args);
    const plainObserver = new Client(url, small.plain.args);
    const plainNarrow = new Client(url, solo.plain.args);
    const typist = new Device(path("typist"), url, typed.args, ids);
    const stringTypist = new Device(path("string"), url, written.ours.args, heads);
    const plainTypist = new Client(url, written.plain.args, heads);
    const plainWide = new Client(url, large.plain.args);
    const row = (ids: string[], at: number) => {
      const held = ids[at % ids.length];
      if (held === undefined) throw new Error("gap: the list holds no row");
      return held;
    };
    const change = async (
      viewer: Device | Client,
      id: string,
      value: string,
      scheduled: boolean,
    ) => {
      const since = await work.mark();
      viewer.wire.clear();
      const from = performance.now();
      await hosted.mutation(set, { id, plain: value });
      const { ms } = await bounded("the change to show", viewer.shows(id, value, from));
      if (viewer instanceof Device) await bounded("the device to settle", viewer.settle());
      const bytes = viewer.wire.received;
      return { ms, bytes, cost: await work.since(since, undefined, scheduled) };
    };
    const sizes = [
      [SMALL, solo, { ours: narrow, plain: plainNarrow }],
      [LARGE, large, { ours: wide, plain: plainWide }],
    ] as const;
    try {
      stage = "open";
      await bounded(
        "the devices to hold their lists",
        Promise.all([
          writer.hold(SMALL),
          observer.hold(SMALL),
          narrow.hold(SMALL),
          typist.hold(SMALL),
          stringTypist.hold(SMALL),
          wide.hold(LARGE),
          reopened.hold(SMALL).then(() => reopened.replica.close()),
          reopenedWide.hold(LARGE).then(() => reopenedWide.replica.close()),
          plainWriter.hold(SMALL),
          plainObserver.hold(SMALL),
          plainNarrow.hold(SMALL),
          plainTypist.hold(SMALL),
          plainWide.hold(LARGE),
        ]),
      );
      stage = "start";
      for (const [, lists, viewers] of sizes)
        for (const side of ["ours", "plain"] as const)
          await change(viewers[side], row(lists[side].ids, 0), `steady ${side} start`, false);
      const keystroke = async (rich: boolean) => {
        stage = `keystroke ${rich ? "rich" : "string"}`;
        const since = await work.mark();
        const targets = rich ? [written.plain] : [written.ours, written.plain];
        if (!rich) stringTypist.frames.take();
        await hosted.mutation(keyed, {
          ...(rich ? { body: row(typed.ids, SMALL - 1) } : {}),
          strings: targets.map(({ run }) => ({ run, n: SMALL - 1 })),
          text: "x",
        });
        const at = await bounded(
          "the plain list's rerun to be logged",
          work.flushed(since, "notes:keyed", "watch:heads"),
        );
        if (!rich)
          await bounded("the string typist's rows fetch to land", stringTypist.frames.settled());
        await bounded(
          "the typists to settle",
          Promise.all([typist.settle(), stringTypist.settle()]),
        );
        return {
          ours: await work.since(at, ["embedded:pull"]),
          plain: await work.since(at, ["watch:heads"]),
        };
      };
      typist.frames.take();
      await keystroke(true);
      await bounded("the body's start to land", typist.frames.settled());
      await keystroke(false);

      for (let round = 0; round < ROUNDS; round += 1) {
        for (const side of ["ours", "plain"] as const) {
          stage = `edit ${side} ${round}`;
          const [first, second] =
            side === "ours" ? [writer, observer] : [plainWriter, plainObserver];
          const id = row(small[side].ids, round);
          const value = `${side} ${round}`;
          const since = await work.mark();
          first.wire.clear();
          const from = performance.now();
          const written = first
            .mutation(set, { id, plain: value })
            .then(() => performance.now() - from);
          const [own, other] = await bounded(
            "the edit to show on both devices",
            Promise.all([first.shows(id, value, from), second.shows(id, value, from)]),
          );
          samples.add("mutation call returns", side, await bounded("the mutation", written));
          samples.add("own edit shown on the writer", side, own.ms);
          samples.add("own edit: bytes received before it shows", side, own.bytes);
          samples.add("edit shown on a second device", side, other.ms);
          if (side === "ours")
            await bounded(
              "the devices to settle",
              Promise.all([writer.settle(), observer.settle()]),
            );
          const cost = await work.since(since);
          samples.add("edit: deployment runs (two devices hold the list)", side, cost.runs);
          samples.tally("edit: deployment runs (two devices hold the list)", side, cost.by);
          samples.add("edit: documents the deployment reads", side, cost.documents);
        }

        for (const [rows, lists, store, changed] of [
          [
            SMALL,
            small,
            "reopen",
            (side: Side) => [row(small[side].ids, round), `${side} ${round}`],
          ],
          [
            LARGE,
            large,
            "reopen-wide",
            (side: Side) =>
              round === 0
                ? undefined
                : [row(large[side].ids, round), `hosted ${side} ${round - 1}`],
          ],
        ] as const) {
          stage = `reopen ${rows} ${round}`;
          const measure = (
            what:
              | "cold start to the rows shown"
              | "cold start to the changed row shown"
              | "bytes received before the rows show"
              | "deployment runs until idle"
              | "documents read until idle",
          ) => `reopen of ${rows} rows: ${what}` as const;
          const shows = (side: Side) => {
            const last = changed(side);
            return (page: Page) =>
              last === undefined ||
              page.page.some((held) => held._id === last[0] && held.plain === last[1]);
          };
          const reopenSince = await work.mark();
          const reopen = new Device(path(store), url, lists.ours.args);
          const cold = performance.now();
          await bounded(
            "the store to open and show",
            reopen.replica.open(true).then(() => {
              reopen.watch();
              return reopen.replica.until<Page>(
                titled,
                lists.ours.args,
                (page) => page.page.length === rows,
              );
            }),
          );
          samples.add(measure("cold start to the rows shown"), "ours", performance.now() - cold);
          samples.add(measure("bytes received before the rows show"), "ours", reopen.wire.received);
          await bounded(
            "the changed row to show",
            reopen.replica.until<Page>(titled, lists.ours.args, shows("ours")),
          );
          samples.add(
            measure("cold start to the changed row shown"),
            "ours",
            performance.now() - cold,
          );
          await bounded("the reopened device to settle", reopen.settle());
          await reopen.replica.close();
          if (reopen.first === undefined || !shows("ours")(reopen.first))
            failures.push(`${stage}: the first answer showed the changed row before it landed`);
          if (reopen.flashes > 0)
            failures.push(
              `${stage}: the list loaded again ${reopen.flashes} times after answering`,
            );
          const reopenCost = await work.since(reopenSince);
          samples.add(measure("deployment runs until idle"), "ours", reopenCost.runs);
          samples.tally(measure("deployment runs until idle"), "ours", reopenCost.by);
          samples.add(measure("documents read until idle"), "ours", reopenCost.documents);
          const plainSince = await work.mark();
          const fresh = new Client(url, lists.plain.args);
          const plainCold = performance.now();
          await bounded("plain Convex to answer", fresh.hold(rows));
          samples.add(
            measure("cold start to the rows shown"),
            "plain",
            performance.now() - plainCold,
          );
          samples.add(measure("bytes received before the rows show"), "plain", fresh.wire.received);
          await bounded("plain Convex to show the changed row", fresh.until(shows("plain")));
          samples.add(
            measure("cold start to the changed row shown"),
            "plain",
            performance.now() - plainCold,
          );
          await fresh.close();
          const plainCost = await work.since(plainSince);
          samples.add(measure("deployment runs until idle"), "plain", plainCost.runs);
          samples.tally(measure("deployment runs until idle"), "plain", plainCost.by);
          samples.add(measure("documents read until idle"), "plain", plainCost.documents);
        }

        for (const [rows, lists, viewers] of sizes) {
          for (const side of ["ours", "plain"] as const) {
            stage = `change ${side} ${rows} ${round}`;
            const id = row(lists[side].ids, round + 1);
            const { bytes, cost } = await change(
              viewers[side],
              id,
              `hosted ${side} ${round}`,
              false,
            );
            samples.add(`one-row change to ${rows} held rows: bytes received`, side, bytes);
            samples.add(`one-row change to ${rows} held rows: deployment runs`, side, cost.runs);
            samples.tally(`one-row change to ${rows} held rows: deployment runs`, side, cost.by);
            samples.add(
              `one-row change to ${rows} held rows: documents read`,
              side,
              cost.documents,
            );
          }
        }

        for (const [rows, lists, viewers] of sizes) {
          for (const side of ["ours", "plain"] as const) {
            stage = `steady ${side} ${rows} ${round}`;
            const id = row(lists[side].ids, 0);
            const value = `steady ${side} ${round}`;
            const { ms, bytes, cost } = await change(viewers[side], id, value, side === "ours");
            samples.add(`steady change to ${rows} held rows: shown`, side, ms);
            samples.add(`steady change to ${rows} held rows: bytes received`, side, bytes);
            samples.add(`steady change to ${rows} held rows: deployment runs`, side, cost.runs);
            samples.tally(`steady change to ${rows} held rows: deployment runs`, side, cost.by);
            samples.add(`steady change to ${rows} held rows: documents read`, side, cost.documents);
          }
        }

        for (const side of ["ours", "plain"] as const) {
          stage = `pages ${side} ${round}`;
          const whole = (
            what:
              | "cold start to the last page shown"
              | "deployment runs"
              | "documents read"
              | "answers from Convex's cache",
          ) => `whole ${LARGE} plain-field rows, ${PAGE} a page: ${what}` as const;
          const since = await work.mark();
          const from = performance.now();
          const viewer =
            side === "ours"
              ? new Device(path(`pages-${round}`), url, plainList.ours.args, paged)
              : new Client(url, plainList.plain.args, paged);
          if (viewer instanceof Device)
            await bounded("the store to open", viewer.replica.open(true));
          let cursor: string | null = null;
          for (let held = 0; held < LARGE;) {
            const asked = performance.now();
            const page: Page = await bounded(
              "a page to show",
              viewer.page(
                { run: plainList[side].run, paginationOpts: { numItems: PAGE, cursor } },
                (answer) => answer.page.length === PAGE || answer.isDone,
              ),
            );
            if (cursor !== null)
              samples.add(
                `later page of ${LARGE} plain-field rows, ${PAGE} a page: asked to shown`,
                side,
                performance.now() - asked,
              );
            held += page.page.length;
            if (page.isDone) break;
            cursor = page.continueCursor;
          }
          samples.add(whole("cold start to the last page shown"), side, performance.now() - from);
          if (viewer instanceof Device) {
            await bounded("the paging device to settle", viewer.settle());
            await viewer.replica.close();
          } else await viewer.close();
          const cost = await work.since(since);
          samples.add(whole("deployment runs"), side, cost.runs);
          samples.tally(whole("deployment runs"), side, cost.by);
          samples.add(whole("documents read"), side, cost.documents);
          samples.add(whole("answers from Convex's cache"), side, cost.cached);
        }

        for (const [rich, label] of [
          [true, "rich-text"],
          [false, "string-field"],
        ] as const) {
          const cost = await keystroke(rich);
          for (const side of ["ours", "plain"] as const) {
            samples.add(
              `${label} keystroke beside ${SMALL} held rows: list reruns`,
              side,
              cost[side].runs,
            );
            samples.add(
              `${label} keystroke beside ${SMALL} held rows: documents read`,
              side,
              cost[side].documents,
            );
          }
        }
      }

      for (const [name, device] of Object.entries({
        writer,
        observer,
        narrow,
        wide,
        typist,
        stringTypist,
      }))
        if (device.flashes > 0)
          failures.push(`${name}: the list loaded again ${device.flashes} times after answering`);

      stage = "offline";
      await writer.replica.online(false);
      await bounded(
        "the writer to read offline",
        writer.replica.replication((state) => state.status !== "online"),
      );
      for (let round = 0; round < ROUNDS; round += 1) {
        const from = performance.now();
        const page = await bounded(
          "the offline read",
          writer.replica.query(titled, small.ours.args),
        );
        const ms = performance.now() - from;
        if (!record(page) || !Array.isArray(page.page) || page.page.length !== SMALL)
          throw new Error(`gap: the offline read answered ${JSON.stringify(page).slice(0, 80)}`);
        samples.add(`read while offline: ${SMALL} rows`, "ours", ms);
      }
    } catch (error) {
      failures.push(String(error));
    }
    clearTimeout(guard);
    const table = MEASURES.map(([measure, unit]) => {
      const ours = samples.median(measure, "ours");
      const plain = samples.median(measure, "plain");
      return { measure, unit, ours, plain, ratio: GapCheck.ratio(ours, plain) };
    });
    for (const rows of [SMALL, LARGE] as const) {
      const measure = `one-row change to ${rows} held rows: deployment runs` as const;
      const runs = samples.median(measure, "ours") ?? 0;
      if (runs > GapCheck.CHANGE_RUNS)
        failures.push(`${measure}: ${runs} runs, past the ${GapCheck.CHANGE_RUNS} the rules allow`);
    }
    for (const rows of [SMALL, LARGE] as const) {
      const measure = `reopen of ${rows} rows: deployment runs until idle` as const;
      const runs = samples.median(measure, "ours") ?? 0;
      if (runs > GapCheck.REOPEN_RUNS)
        failures.push(`${measure}: ${runs} runs, past the ${GapCheck.REOPEN_RUNS} the rules allow`);
      const received = `reopen of ${rows} rows: bytes received before the rows show` as const;
      const [ours, plain] = [samples.median(received, "ours"), samples.median(received, "plain")];
      if (ours === undefined || plain === undefined || ours >= plain)
        failures.push(`${received}: ${ours} bytes, not below plain Convex's ${plain}`);
    }
    const cached =
      `whole ${LARGE} plain-field rows, ${PAGE} a page: answers from Convex's cache` as const;
    const shared = samples.median(cached, "ours") ?? 0;
    if (shared < GapCheck.LATER)
      failures.push(`${cached}: ${shared}, below the ${GapCheck.LATER} later pages it opens`);
    const bytes = `one-row change to ${SMALL} held rows: bytes received` as const;
    const [ours, plain] = [samples.median(bytes, "ours"), samples.median(bytes, "plain")];
    if (ours === undefined || plain === undefined || ours >= plain)
      failures.push(`${bytes}: ${ours} bytes, not below plain Convex's ${plain}`);
    for (const [measure] of MEASURES)
      for (const side of ["ours", "plain"] as const)
        if (
          samples.count(measure, side) < ROUNDS &&
          !(side === "plain" && measure.startsWith("read while offline"))
        )
          failures.push(
            `${measure}: ${side} measured ${samples.count(measure, side)} of ${ROUNDS} rounds`,
          );
    console.log(GapCheck.render(table));
    console.log(GapCheck.spent(samples.raw().by));
    for (const failure of failures) console.error(`gap: ${failure}`);
    const row0: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "gap",
      phase: "once",
      ops: ROUNDS,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const result = {
      browser: "node",
      rows: [row0],
      scale,
      rounds: ROUNDS,
      table,
      samples: samples.raw(),
      check: { pass: failures.length === 0, failures },
    };
    const report = `${out}.backend.${scale}.gap.json`;
    mkdirSync(dirname(report), { recursive: true });
    writeFileSync(report, JSON.stringify(result, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  static ratio(ours: number | undefined, plain: number | undefined): string {
    if (ours === undefined || plain === undefined) return "n/a";
    if (plain === 0) return ours === 0 ? "-" : "inf";
    return `${(ours / plain).toFixed(2)}x`;
  }

  /** Each function's runs, documents and execution ms in a measure, per round. */
  static spent(by: Record<string, Record<string, Spent>>): string {
    const lines = Object.entries(by).flatMap(([key, functions]) =>
      Object.entries(functions).map(
        ([identifier, { runs, documents, ms }]) =>
          `${key.replace("|", " (")}) ${identifier}: ${(runs / ROUNDS).toFixed(1)} runs, ` +
          `${(documents / ROUNDS).toFixed(0)} documents, ${(ms / ROUNDS).toFixed(1)} ms`,
      ),
    );
    return ["per round, by function:", ...lines].join("\n");
  }

  static render(
    table: { measure: string; unit: string; ours?: number; plain?: number; ratio: string }[],
  ): string {
    const show = (value: number | undefined, unit: string) =>
      value === undefined
        ? "not available"
        : `${Number.isInteger(value) ? value : value.toFixed(1)} ${unit}`;
    const rows = table.map(({ measure, unit, ours, plain, ratio }) => [
      measure,
      show(ours, unit),
      show(plain, unit),
      ratio,
    ]);
    const lines = [["measure", "ours", "plain Convex", "ratio"], ...rows];
    const widths = [0, 1, 2, 3].map((at) =>
      Math.max(...lines.map((line) => line[at]?.length ?? 0)),
    );
    return lines
      .map((line) =>
        line
          .map((cell, at) => cell.padEnd(widths[at] ?? 0))
          .join("  ")
          .trimEnd(),
      )
      .join("\n");
  }
}
