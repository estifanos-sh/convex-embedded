import { mkdirSync, writeFileSync } from "node:fs";
import { availableParallelism, loadavg } from "node:os";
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
import type { Control } from "../../../docs/spec/fields/log.yaml";
import type { Holds, OwnWrites } from "../../../docs/spec/queries/watches.yaml";
import type { CatchUp, Cost, Stateless, Watch } from "../../../docs/spec/sync/pages.yaml";

const SMALL = 64;
const LARGE = 640;
const PAGE = 64;
const ROUNDS = 20;

type Page = {
  page: { _id: string; plain?: string; body?: string; n?: number }[];
  isDone: boolean;
  continueCursor: string;
};
type Args = Record<string, Value>;

const SIDES = ["ours", "replicated", "plain"] as const;
type Lane = (typeof SIDES)[number];
type Side = Lane | "wrapped" | "bare";

const LABELS: Record<Side, string> = {
  ours: "ours (device)",
  replicated: "Convex client on our replicated functions",
  plain: "true plain Convex",
  wrapped: "ConvexClient, counting socket",
  bare: "ConvexClient, bare socket",
};

const query = (name: string) => makeFunctionReference<"query">(name);
const mutation = (name: string) => makeFunctionReference<"mutation">(name);

const API = {
  ours: {
    seed: mutation("notes:seed"),
    titled: query("notes:titled"),
    set: mutation("notes:set"),
    strings: mutation("watch:seed"),
    paged: query("watch:paged"),
    bump: mutation("watch:bump"),
    heads: query("watch:heads"),
  },
  plain: {
    seed: mutation("controls:seed"),
    titled: query("controls:rows"),
    set: mutation("controls:set"),
    strings: mutation("controls:seed"),
    paged: query("controls:rows"),
    bump: mutation("controls:bump"),
    heads: query("controls:heads"),
  },
};
const api = (side: Lane) => (side === "plain" ? API.plain : API.ours);
const ids = query("notes:ids");
const keyed = mutation("notes:keyed");
const plainKeyed = mutation("controls:keyed");
const noop = mutation("controls:noop");
const empty = query("controls:empty");
const point = query("controls:point");
const titled = API.ours.titled;
const set = API.ours.set;

const EDITED = [
  "collaborative text field (notes.plain, e.text())",
  "string field (watch.body)",
] as const;
type Edited = (typeof EDITED)[number];

const edits = (kind: Edited) =>
  [
    [`edit of a ${kind}: own edit shown on the writer`, "ms"],
    [`edit of a ${kind}: bytes received before it shows`, "bytes"],
    [`edit of a ${kind}: mutation call returns`, "ms"],
    [`edit of a ${kind}: shown on a second device`, "ms"],
    [`edit of a ${kind}: deployment runs (two devices hold the list)`, "runs"],
    [`edit of a ${kind}: documents the deployment reads`, "documents"],
  ] as const;

const CACHES = ["list already answered (cached)", "list never answered (uncached)"] as const;
type Cache = (typeof CACHES)[number];

const pages = (cache: Cache) =>
  [
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: store open`, "ms"],
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: first page shown`, "ms"],
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: each later page asked to shown`, "ms"],
    [
      `${LARGE} string-field rows, ${PAGE} a page, ${cache}: cold start to the last page shown`,
      "ms",
    ],
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: store settled and closed`, "ms"],
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: deployment runs`, "runs"],
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: documents read`, "documents"],
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: bytes received`, "bytes"],
    [`${LARGE} string-field rows, ${PAGE} a page, ${cache}: answers from Convex's cache`, "runs"],
  ] as const;

const MEASURES = [
  ["floor: empty mutation round trip", "ms"],
  ["floor: empty query round trip", "ms"],
  ["floor: read of 1 row by index", "ms"],
  ["floor: read of 1 row by index: documents read", "documents"],
  ["floor: new client to its first answer (empty query)", "ms"],
  ...edits(EDITED[0]),
  ...edits(EDITED[1]),
  [`reopen of ${SMALL} rows: store open`, "ms"],
  [`reopen of ${SMALL} rows: cold start to the rows shown`, "ms"],
  [`reopen of ${SMALL} rows: cold start to the changed row shown`, "ms"],
  [`reopen of ${SMALL} rows: bytes received before the rows show`, "bytes"],
  [`reopen of ${SMALL} rows: deployment runs until idle`, "runs"],
  [`reopen of ${SMALL} rows: documents read until idle`, "documents"],
  [`reopen of ${LARGE} rows: store open`, "ms"],
  [`reopen of ${LARGE} rows: cold start to the rows shown`, "ms"],
  [`reopen of ${LARGE} rows: cold start to the changed row shown`, "ms"],
  [`reopen of ${LARGE} rows: bytes received before the rows show`, "bytes"],
  [`reopen of ${LARGE} rows: deployment runs until idle`, "runs"],
  [`reopen of ${LARGE} rows: documents read until idle`, "documents"],
  ...pages(CACHES[0]),
  ...pages(CACHES[1]),
  [`read while offline: ${SMALL} rows`, "ms"],
  [`first change to ${SMALL} held rows: shown`, "ms"],
  [`first change to ${LARGE} held rows: shown`, "ms"],
  [`first change to ${SMALL} held rows: bytes received`, "bytes"],
  [`first change to ${LARGE} held rows: bytes received`, "bytes"],
  [`first change to ${SMALL} held rows: deployment runs`, "runs"],
  [`first change to ${LARGE} held rows: deployment runs`, "runs"],
  [`first change to ${SMALL} held rows: documents read`, "documents"],
  [`first change to ${LARGE} held rows: documents read`, "documents"],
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

const ONLY_OURS = /^read while offline|: store open$|: store settled and closed$/;
const QUIET_LOAD = availableParallelism() / 2;

const sidesOf = (measure: string): readonly Side[] =>
  measure.startsWith("floor:") ? ["wrapped", "bare"] : ONLY_OURS.test(measure) ? ["ours"] : SIDES;

type Measure = (typeof MEASURES)[number][0];

/** What one function's runs over a measure cost the deployment, summed over the rounds. */
type Spent = { runs: number; documents: number; ms: number };

class Samples {
  readonly #values = new Map<string, number[]>();
  readonly #by = new Map<string, Record<string, Spent>>();
  readonly #loads = new Map<string, number[]>();

  add(measure: Measure, side: Side, value: number): void {
    const key = `${measure}|${side}`;
    this.#values.set(key, [...(this.#values.get(key) ?? []), value]);
    this.#loads.set(key, [...(this.#loads.get(key) ?? []), loadavg()[0] ?? 0]);
  }

  load(measure: Measure, side: Side): number | undefined {
    return Samples.middle(this.#loads.get(`${measure}|${side}`) ?? []);
  }

  count(measure: Measure, side: Side): number {
    return this.#values.get(`${measure}|${side}`)?.length ?? 0;
  }

  median(measure: Measure, side: Side): number | undefined {
    return Samples.middle(this.#values.get(`${measure}|${side}`) ?? []);
  }

  private static middle(values: number[]): number | undefined {
    const sorted = [...values].sort((a, b) => a - b);
    const middle = Math.floor(sorted.length / 2);
    const high = sorted[middle];
    const low = sorted[middle - 1];
    if (high === undefined) return undefined;
    return sorted.length % 2 === 1 || low === undefined ? high : (low + high) / 2;
  }

  raw(): {
    values: Record<string, number[]>;
    loads: Record<string, number[]>;
    by: Record<string, Record<string, Spent>>;
  } {
    return {
      values: Object.fromEntries(this.#values),
      loads: Object.fromEntries(this.#loads),
      by: Object.fromEntries(this.#by),
    };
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

  async shows(
    reached: (page: Page) => boolean,
    from: number,
  ): Promise<{ ms: number; bytes: number }> {
    await this.replica.until<Page>(this.query, this.args, reached);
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

  async shows(
    reached: (page: Page) => boolean,
    from: number,
  ): Promise<{ ms: number; bytes: number }> {
    await this.until(reached);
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

const noted = (side: Lane, id: string, value: string) => (page: Page) =>
  page.page.some(
    (row) => row._id === id && (side === "plain" ? row.body === value : row.plain === value),
  );

const bodied = (n: number, body: string) => (page: Page) =>
  page.page.some((row) => row.n === n && row.body === body);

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

  async settled(since: number, runs: number): Promise<void> {
    await this.marks.until(
      since,
      (events) =>
        events.filter((event) => event.identifier === "_embedded/transport/_settle:run").length >=
        runs,
    );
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
 * The `gap` check ({@link OwnWrites}, {@link Cost}, {@link Lazy}, {@link Holds},
 * {@link Stateless}): what a device does beside Convex's own client on the same backend, each
 * measure in `ROUNDS` interleaved rounds on the client's clock and in counted work, medians
 * reported. Three lanes run each measure: the device on our replicated functions; Convex's client
 * on those same functions; and Convex's client on ordinary functions (`linear/convex/controls.ts`)
 * that import nothing from embedded. The floor rows time the harness and backend alone.
 */
export class GapCheck {
  /** {@link Cost}: the mutation. */
  private static readonly MUTATION = 1;

  /** {@link Cost}: the run again of the `rows` read the one page a viewer holds. */
  private static readonly ROWS = 1;

  /** {@link Watch}: the `rows` read held again naming the row the change wrote. */
  private static readonly AGAIN = 1;

  private static readonly OPEN = 1;

  /** {@link Control}: the fold of the field's row, and the successor it hands. */
  static readonly SETTLE = 2;

  static readonly CHANGE_RUNS =
    GapCheck.MUTATION + GapCheck.ROWS + GapCheck.AGAIN + GapCheck.SETTLE;

  /** {@link CatchUp}: what a change made while the store was closed costs, its mutation aside. */
  static readonly REOPEN_RUNS = GapCheck.ROWS + GapCheck.AGAIN + GapCheck.OPEN;

  /** {@link Stateless}: the later pages a whole-list open asks, each one Convex's cached run. */
  private static readonly LATER = LARGE / PAGE - 1;

  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs, plain: control = url } = this.setting;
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
    const plainHosted = control === url ? hosted : new ConvexHttpClient(control);
    const plainWork =
      control === url
        ? work
        : new Work(new Marks(`${out}.backend.plain.functions.jsonl`), plainHosted);
    const venue = (side: Lane) =>
      side === "plain"
        ? { url: control, hosted: plainHosted, work: plainWork }
        : { url, hosted, work };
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
    const forSides = async <T>(make: (side: Lane) => Promise<T>): Promise<Record<Lane, T>> => ({
      ours: await make("ours"),
      replicated: await make("replicated"),
      plain: await make("plain"),
    });
    const notes = async (name: string, side: Lane, rows: number) => {
      stage = `seed ${name} ${side}`;
      const of = `${run}:${name}:${side}`;
      const made = await venue(side).hosted.mutation(api(side).seed, { run: of, count: rows });
      return {
        run: of,
        args: { run: of, paginationOpts: { numItems: rows, cursor: null } },
        ids: Array.isArray(made) ? made.map(String) : [],
      };
    };
    const texts = async (name: string, side: Lane, count: number, numItems: number) => {
      stage = `seed ${name} ${side}`;
      const of = `${run}:${name}:${side}`;
      await venue(side).hosted.mutation(api(side).strings, { run: of, count, bytes: 40 });
      return { run: of, args: { run: of, paginationOpts: { numItems, cursor: null } } };
    };
    const small = await forSides((side) => notes("small", side, SMALL));
    const solo = await forSides((side) => notes("solo", side, SMALL));
    const typed = await notes("typed", "ours", SMALL);
    const written = await forSides((side) => texts("strings", side, SMALL, SMALL));
    const edited = await forSides((side) => texts("edited", side, SMALL, SMALL));
    const plainList = await forSides((side) => texts("listed", side, LARGE, PAGE));
    const large = await forSides((side) => notes("large", side, LARGE));
    stage = "seed floor";
    const floorRun = `${run}:floor`;
    await hosted.mutation(API.plain.seed, { run: floorRun, count: 1 });
    const path = (name: string) => join(stores, `gap-${run}`, `${name}.db`);
    const viewer = (side: Lane, name: string, args: Args, query: typeof titled): Device | Client =>
      side === "ours"
        ? new Device(path(name), url, args, query)
        : new Client(venue(side).url, args, query);
    const settle = (held: Device | Client) =>
      held instanceof Device ? held.settle() : Promise.resolve();
    const held = {
      ours: {} as Record<string, Device | Client>,
      replicated: {} as Record<string, Device | Client>,
      plain: {} as Record<string, Device | Client>,
    };
    for (const side of SIDES) {
      const { titled: list, paged: rows, heads: lean } = api(side);
      held[side] = {
        writer: viewer(side, "writer", small[side].args, list),
        observer: viewer(side, "observer", small[side].args, list),
        narrow: viewer(side, "narrow", solo[side].args, list),
        wide: viewer(side, "wide", large[side].args, list),
        stringWriter: viewer(side, "string-writer", edited[side].args, rows),
        stringObserver: viewer(side, "string-observer", edited[side].args, rows),
        stringTypist: viewer(side, "string", written[side].args, lean),
      };
    }
    const at = (side: Lane, name: string): Device | Client => {
      const found = held[side][name];
      if (found === undefined) throw new Error(`gap: no ${name} viewer`);
      return found;
    };
    const typist = new Device(path("typist"), url, typed.args, ids);
    const floor = {
      wrapped: new ConvexClient(url, { webSocketConstructor: new Wire().socket(() => {}) }),
      bare: new ConvexClient(url),
    };
    const row = (ids: string[], at: number) => {
      const found = ids[at % ids.length];
      if (found === undefined) throw new Error("gap: the list holds no row");
      return found;
    };
    const change = async (
      side: Lane,
      viewing: Device | Client,
      id: string,
      value: string,
      scheduled: boolean,
    ) => {
      const since = await venue(side).work.mark();
      viewing.wire.clear();
      const from = performance.now();
      await venue(side).hosted.mutation(
        api(side).set,
        side === "plain" ? { id, body: value } : { id, plain: value },
      );
      const { ms } = await bounded(
        "the change to show",
        viewing.shows(noted(side, id, value), from),
      );
      await bounded("the device to settle", settle(viewing));
      if (side !== "plain")
        await bounded(
          "the field's fold and its successor",
          venue(side).work.settled(since, GapCheck.SETTLE),
        );
      const bytes = viewing.wire.received;
      return { ms, bytes, cost: await venue(side).work.since(since, undefined, scheduled) };
    };
    const sizes = [
      [SMALL, solo, "narrow"],
      [LARGE, large, "wide"],
    ] as const;
    let nonce = 0;
    try {
      stage = "open";
      await bounded(
        "the devices to hold their lists",
        Promise.all([
          ...SIDES.flatMap((side) => [
            at(side, "writer").hold(SMALL),
            at(side, "observer").hold(SMALL),
            at(side, "narrow").hold(SMALL),
            at(side, "wide").hold(LARGE),
            at(side, "stringWriter").hold(SMALL),
            at(side, "stringObserver").hold(SMALL),
            at(side, "stringTypist").hold(SMALL),
          ]),
          typist.hold(SMALL),
          floor.wrapped.mutation(noop, { nonce: -1 }),
          floor.bare.mutation(noop, { nonce: -2 }),
        ]),
      );
      const reopened = new Device(path("reopen"), url, small.ours.args);
      await bounded(
        "the reopened stores to hold their lists",
        Promise.all([
          reopened.hold(SMALL).then(() => reopened.replica.close()),
          (async () => {
            const wide = new Device(path("reopen-wide"), url, large.ours.args);
            await wide.hold(LARGE);
            await wide.replica.close();
          })(),
        ]),
      );
      stage = "start";
      for (const [rows, lists, name] of sizes)
        for (const side of SIDES) {
          const { ms, bytes, cost } = await change(
            side,
            at(side, name),
            row(lists[side].ids, 0),
            `steady ${side} start`,
            false,
          );
          samples.add(`first change to ${rows} held rows: shown`, side, ms);
          samples.add(`first change to ${rows} held rows: bytes received`, side, bytes);
          samples.add(`first change to ${rows} held rows: deployment runs`, side, cost.runs);
          samples.tally(`first change to ${rows} held rows: deployment runs`, side, cost.by);
          samples.add(`first change to ${rows} held rows: documents read`, side, cost.documents);
        }
      const keystroke = async (rich: boolean) => {
        stage = `keystroke ${rich ? "rich" : "string"}`;
        const since = await work.mark();
        const targets = rich ? [written.replicated] : [written.ours, written.replicated];
        const stringTypist = at("ours", "stringTypist");
        await hosted.mutation(keyed, {
          ...(rich ? { body: row(typed.ids, SMALL - 1) } : {}),
          strings: targets.map(({ run }) => ({ run, n: SMALL - 1 })),
          text: "x",
        });
        const sincePlain = await plainWork.mark();
        await plainHosted.mutation(plainKeyed, {
          rows: [{ run: written.plain.run, n: SMALL - 1 }],
          text: "x",
        });
        const when = await bounded(
          "the replicated list's rerun to be logged",
          work.flushed(since, "notes:keyed", "watch:heads"),
        );
        const whenPlain = await bounded(
          "the plain list's rerun to be logged",
          plainWork.flushed(sincePlain, "controls:keyed", "controls:heads"),
        );
        await bounded(
          "the typists to settle",
          Promise.all([typist.settle(), settle(stringTypist)]),
        );
        return {
          ours: await work.since(when, ["embedded:pull"]),
          replicated: await work.since(when, ["watch:heads"]),
          plain: await plainWork.since(whenPlain, ["controls:heads"]),
        };
      };
      await keystroke(true);
      await keystroke(false);

      for (let round = 0; round < ROUNDS; round += 1) {
        stage = `floor ${round}`;
        for (const side of ["wrapped", "bare"] as const) {
          const client = floor[side];
          let from = performance.now();
          await bounded("the empty mutation", client.mutation(noop, { nonce: (nonce += 1) }));
          samples.add("floor: empty mutation round trip", side, performance.now() - from);
          from = performance.now();
          await bounded("the empty query", client.query(empty, { nonce: (nonce += 1) }));
          samples.add("floor: empty query round trip", side, performance.now() - from);
          const since = await work.mark();
          from = performance.now();
          await bounded(
            "the one-row read",
            client.query(point, { run: floorRun, nonce: (nonce += 1) }),
          );
          samples.add("floor: read of 1 row by index", side, performance.now() - from);
          const cost = await work.since(since);
          samples.add("floor: read of 1 row by index: documents read", side, cost.documents);
          from = performance.now();
          const fresh =
            side === "wrapped"
              ? new ConvexClient(url, { webSocketConstructor: new Wire().socket(() => {}) })
              : new ConvexClient(url);
          await bounded("the new client's answer", fresh.query(empty, { nonce: (nonce += 1) }));
          samples.add(
            "floor: new client to its first answer (empty query)",
            side,
            performance.now() - from,
          );
          await fresh.close();
        }

        for (const kind of EDITED) {
          const text = kind === EDITED[0];
          for (const side of SIDES) {
            stage = `edit ${kind} ${side} ${round}`;
            const first = at(side, text ? "writer" : "stringWriter");
            const second = at(side, text ? "observer" : "stringObserver");
            const value = `${side} ${round}`;
            const n = round % SMALL;
            const id = row(small[side].ids, round);
            const reached = text ? noted(side, id, value) : bodied(n, value);
            const api_ = api(side);
            const since = await venue(side).work.mark();
            first.wire.clear();
            const from = performance.now();
            const sent = text
              ? first.mutation(
                  api_.set,
                  side === "plain" ? { id, body: value } : { id, plain: value },
                )
              : first.mutation(api_.bump, { run: edited[side].run, n, body: value });
            const written = sent.then(() => performance.now() - from);
            const [own, other] = await bounded(
              "the edit to show on both devices",
              Promise.all([first.shows(reached, from), second.shows(reached, from)]),
            );
            samples.add(
              `edit of a ${kind}: mutation call returns`,
              side,
              await bounded("the mutation", written),
            );
            samples.add(`edit of a ${kind}: own edit shown on the writer`, side, own.ms);
            samples.add(`edit of a ${kind}: bytes received before it shows`, side, own.bytes);
            samples.add(`edit of a ${kind}: shown on a second device`, side, other.ms);
            await bounded("the devices to settle", Promise.all([settle(first), settle(second)]));
            const cost = await venue(side).work.since(since);
            const runs = `edit of a ${kind}: deployment runs (two devices hold the list)` as const;
            samples.add(runs, side, cost.runs);
            samples.tally(runs, side, cost.by);
            samples.add(`edit of a ${kind}: documents the deployment reads`, side, cost.documents);
          }
        }

        for (const [rows, lists, store, changed] of [
          [
            SMALL,
            small,
            "reopen",
            (side: Lane) => [row(small[side].ids, round), `${side} ${round}`],
          ],
          [
            LARGE,
            large,
            "reopen-wide",
            (side: Lane) =>
              round === 0
                ? undefined
                : [row(large[side].ids, round), `hosted ${side} ${round - 1}`],
          ],
        ] as const) {
          stage = `reopen ${rows} ${round}`;
          const measure = (
            what:
              | "store open"
              | "cold start to the rows shown"
              | "cold start to the changed row shown"
              | "bytes received before the rows show"
              | "deployment runs until idle"
              | "documents read until idle",
          ) => `reopen of ${rows} rows: ${what}` as const;
          const shows = (side: Lane) => {
            const last = changed(side);
            return (page: Page) =>
              last === undefined || noted(side, last[0] ?? "", last[1] ?? "")(page);
          };
          const reopenSince = await work.mark();
          const reopen = new Device(path(store), url, lists.ours.args);
          const cold = performance.now();
          await bounded("the store to open", reopen.replica.open(true));
          samples.add(measure("store open"), "ours", performance.now() - cold);
          reopen.watch();
          await bounded(
            "the rows to show",
            reopen.replica.until<Page>(
              titled,
              lists.ours.args,
              (page) => page.page.length === rows,
            ),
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
          for (const side of ["replicated", "plain"] as const) {
            const plainSince = await venue(side).work.mark();
            const fresh = new Client(venue(side).url, lists[side].args, api(side).titled);
            const plainCold = performance.now();
            await bounded("Convex's client to answer", fresh.hold(rows));
            samples.add(
              measure("cold start to the rows shown"),
              side,
              performance.now() - plainCold,
            );
            samples.add(measure("bytes received before the rows show"), side, fresh.wire.received);
            await bounded("Convex's client to show the changed row", fresh.until(shows(side)));
            samples.add(
              measure("cold start to the changed row shown"),
              side,
              performance.now() - plainCold,
            );
            await fresh.close();
            const plainCost = await venue(side).work.since(plainSince);
            samples.add(measure("deployment runs until idle"), side, plainCost.runs);
            samples.tally(measure("deployment runs until idle"), side, plainCost.by);
            samples.add(measure("documents read until idle"), side, plainCost.documents);
          }
        }

        for (const [rows, lists, name] of sizes) {
          for (const side of SIDES) {
            stage = `change ${side} ${rows} ${round}`;
            const id = row(lists[side].ids, round + 1);
            const { bytes, cost } = await change(
              side,
              at(side, name),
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

        for (const [rows, lists, name] of sizes) {
          for (const side of SIDES) {
            stage = `steady ${side} ${rows} ${round}`;
            const id = row(lists[side].ids, 0);
            const value = `steady ${side} ${round}`;
            const { ms, bytes, cost } = await change(
              side,
              at(side, name),
              id,
              value,
              side === "ours",
            );
            samples.add(`steady change to ${rows} held rows: shown`, side, ms);
            samples.add(`steady change to ${rows} held rows: bytes received`, side, bytes);
            samples.add(`steady change to ${rows} held rows: deployment runs`, side, cost.runs);
            samples.tally(`steady change to ${rows} held rows: deployment runs`, side, cost.by);
            samples.add(`steady change to ${rows} held rows: documents read`, side, cost.documents);
          }
        }

        for (const cache of CACHES) {
          const listing =
            cache === CACHES[0]
              ? plainList
              : await forSides((side) => texts(`listed-${round}`, side, LARGE, PAGE));
          for (const side of SIDES) {
            stage = `pages ${cache} ${side} ${round}`;
            const whole = (
              what:
                | "store open"
                | "first page shown"
                | "each later page asked to shown"
                | "cold start to the last page shown"
                | "store settled and closed"
                | "deployment runs"
                | "documents read"
                | "bytes received"
                | "answers from Convex's cache",
            ) => `${LARGE} string-field rows, ${PAGE} a page, ${cache}: ${what}` as const;
            const since = await venue(side).work.mark();
            const from = performance.now();
            const paging =
              side === "ours"
                ? new Device(path(`pages-${round}`), url, listing.ours.args, api(side).paged)
                : new Client(venue(side).url, listing[side].args, api(side).paged);
            if (paging instanceof Device) {
              await bounded("the store to open", paging.replica.open(true));
              samples.add(whole("store open"), side, performance.now() - from);
            }
            let cursor: string | null = null;
            for (let have = 0; have < LARGE;) {
              const asked = performance.now();
              const page: Page = await bounded(
                "a page to show",
                paging.page(
                  { run: listing[side].run, paginationOpts: { numItems: PAGE, cursor } },
                  (answer) => answer.page.length === PAGE || answer.isDone,
                ),
              );
              samples.add(
                whole(cursor === null ? "first page shown" : "each later page asked to shown"),
                side,
                performance.now() - asked,
              );
              have += page.page.length;
              if (page.isDone) break;
              cursor = page.continueCursor;
            }
            samples.add(whole("cold start to the last page shown"), side, performance.now() - from);
            if (paging instanceof Device) {
              const closing = performance.now();
              await bounded("the paging device to settle", paging.settle());
              samples.add(whole("bytes received"), side, paging.wire.received);
              await paging.replica.close();
              samples.add(whole("store settled and closed"), side, performance.now() - closing);
            } else {
              samples.add(whole("bytes received"), side, paging.wire.received);
              await paging.close();
            }
            const cost = await venue(side).work.since(since);
            samples.add(whole("deployment runs"), side, cost.runs);
            samples.tally(whole("deployment runs"), side, cost.by);
            samples.add(whole("documents read"), side, cost.documents);
            samples.add(whole("answers from Convex's cache"), side, cost.cached);
          }
        }

        for (const [rich, label] of [
          [true, "rich-text"],
          [false, "string-field"],
        ] as const) {
          const cost = await keystroke(rich);
          for (const side of SIDES) {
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

      for (const side of SIDES)
        for (const [name, device] of Object.entries(held[side]))
          if (device instanceof Device && device.flashes > 0)
            failures.push(`${name}: the list loaded again ${device.flashes} times after answering`);

      stage = "offline";
      const writer = at("ours", "writer");
      if (!(writer instanceof Device)) throw new Error("gap: the writer is not a device");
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
      const sides = sidesOf(measure);
      const values = sides.map((side) => samples.median(measure, side));
      const loads = unit === "ms" ? sides.map((side) => samples.load(measure, side)) : undefined;
      return { measure, unit, sides: [...sides], values, loads };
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
      const read = `reopen of ${rows} rows: documents read until idle` as const;
      const documents = samples.median(read, "plain");
      if (documents !== rows)
        failures.push(`${read}: the plain control read ${documents} documents for ${rows} rows`);
    }
    const oneRow = "floor: read of 1 row by index: documents read" as const;
    for (const side of ["wrapped", "bare"] as const)
      if (samples.median(oneRow, side) !== 1)
        failures.push(`${oneRow}: ${side} read ${samples.median(oneRow, side)} documents`);
    const cached =
      `${LARGE} string-field rows, ${PAGE} a page, ${CACHES[0]}: answers from Convex's cache` as const;
    const shared = samples.median(cached, "ours") ?? 0;
    if (shared < GapCheck.LATER)
      failures.push(`${cached}: ${shared}, below the ${GapCheck.LATER} later pages it opens`);
    const bytes = `one-row change to ${SMALL} held rows: bytes received` as const;
    const [ours, plain] = [samples.median(bytes, "ours"), samples.median(bytes, "plain")];
    if (ours === undefined || plain === undefined || ours >= plain)
      failures.push(`${bytes}: ${ours} bytes, not below plain Convex's ${plain}`);
    for (const [measure] of MEASURES)
      for (const side of sidesOf(measure)) {
        const expected = measure.startsWith("first change") ? 1 : ROUNDS;
        if (samples.count(measure, side) < expected)
          failures.push(
            `${measure}: ${side} measured ${samples.count(measure, side)} of ${expected} rounds`,
          );
      }
    console.log(await GapCheck.machine(url, started));
    console.log(GapCheck.render(table.filter(({ measure }) => measure.startsWith("floor:"))));
    console.log(GapCheck.render(table.filter(({ measure }) => !measure.startsWith("floor:"))));
    console.log(GapCheck.legend());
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
      machine: { cpus: availableParallelism(), quietLoad: QUIET_LOAD, loadAtEnd: loadavg() },
      table,
      samples: samples.raw(),
      check: { pass: failures.length === 0, failures },
    };
    const report = `${out}.backend.${scale}.gap.json`;
    mkdirSync(dirname(report), { recursive: true });
    writeFileSync(report, JSON.stringify(result, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  static ratio(first: number | undefined, second: number | undefined): string {
    if (first === undefined || second === undefined) return "n/a";
    if (second === 0) return first === 0 ? "-" : "inf";
    return `${(first / second).toFixed(2)}x`;
  }

  /** Each function's runs, documents and execution ms in a measure, per round. */
  static spent(by: Record<string, Record<string, Spent>>): string {
    const rounds = (key: string) => (key.startsWith("first change") ? 1 : ROUNDS);
    const lines = Object.entries(by).flatMap(([key, functions]) =>
      Object.entries(functions).map(
        ([identifier, { runs, documents, ms }]) =>
          `${key.replace("|", " (")}) ${identifier}: ${(runs / rounds(key)).toFixed(1)} runs, ` +
          `${(documents / rounds(key)).toFixed(0)} documents, ${(ms / rounds(key)).toFixed(1)} ms`,
      ),
    );
    return ["per round, by function:", ...lines].join("\n");
  }

  static async machine(url: string, started: number): Promise<string> {
    const [one, five, fifteen] = loadavg().map((load) => load.toFixed(2));
    const version = await fetch(`${url}/version`)
      .then((response) => response.text())
      .catch(() => "unreachable");
    return [
      `backend: ${url}, /version ${version.trim()}`,
      `machine: ${availableParallelism()} cpus, load average at the end of the run (1, 5, 15 min) ` +
        `${one}, ${five}, ${fifteen} after ${((performance.now() - started) / 1000).toFixed(0)} s`,
      `an ms row prints the 1-minute load average its samples ran under, one per column, and is ` +
        `marked "not quiet" when any is above ${QUIET_LOAD} (half the cpus; the backend and this ` +
        `run's own devices are part of every load shown)`,
    ].join("\n");
  }

  static legend(): string {
    return [
      "what each column is:",
      `  ${LABELS.ours}: the embedded store on its own thread, on our replicated functions`,
      `  ${LABELS.replicated}: ConvexClient calling notes:* and watch:*, our replicated builders over replicatedTables`,
      `  ${LABELS.plain}: ConvexClient calling controls:*, ordinary defineTable functions importing nothing from embedded`,
      `  ${LABELS.wrapped} / ${LABELS.bare}: the floor, one empty function or one indexed row, with and without the bench's byte-counting WebSocket subclass`,
      "what each row compares:",
      "  edit of a collaborative text field: notes.plain is e.text(), written whole by notes:set (true plain: controls:set on a string)",
      "  edit of a string field: watch.body is v.string(), written by watch:bump (true plain: controls:bump)",
      "  store open: ours only; plain Convex opens no store, its socket connects inside its first page",
      "  first page shown: from asking (ours: after the store opens; plain: from creating the client)",
      "  cold start to the last page shown: from before the store opens (plain: its client's creation)",
      "  store settled and closed: ours only; plain Convex persists nothing",
      "  list already answered: the run every earlier round and the other lanes asked, so Convex's cache holds its pages",
      "  list never answered: a run seeded for this round alone, on each lane",
    ].join("\n");
  }

  static render(
    table: {
      measure: string;
      unit: string;
      sides: Side[];
      values: (number | undefined)[];
      loads?: (number | undefined)[];
    }[],
  ): string {
    const sides = table[0]?.sides ?? [];
    const show = (value: number | undefined, unit: string) =>
      value === undefined
        ? "not available"
        : `${Number.isInteger(value) ? value : value.toFixed(1)} ${unit}`;
    const loaded = (loads: (number | undefined)[] | undefined) => {
      if (loads === undefined) return "";
      const text = loads.map((value) => (value === undefined ? "-" : value.toFixed(1))).join(" / ");
      const busy = loads.some((value) => value !== undefined && value > QUIET_LOAD);
      return `${text}${busy ? " not quiet" : ""}`;
    };
    const first = sides[0];
    const rows = table.map(({ measure, unit, values, loads }) => [
      measure,
      ...values.map((value) => show(value, unit)),
      ...values.slice(1).map((value) => GapCheck.ratio(values[0], value)),
      loaded(loads),
    ]);
    const header = [
      "measure",
      ...sides.map((side) => LABELS[side]),
      ...sides.slice(1).map((side) => `${first} / ${side}`),
      "load, 1 min",
    ];
    const lines = [header, ...rows];
    const widths = header.map((_, at) => Math.max(...lines.map((line) => line[at]?.length ?? 0)));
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
