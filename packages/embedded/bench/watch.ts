import { mkdirSync, writeFileSync } from "node:fs";
import { Paged } from "../src/server/paged";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type {
  Complete,
  Halves,
  Position,
  Unnamed,
} from "../../../docs/spec/queries/pagination.yaml";
import type { Written } from "../../../docs/spec/mutations/settlement.yaml";
import type { Refused, Unheld } from "../../../docs/spec/queries/watches.yaml";
import type { Cost } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const window = makeFunctionReference<"query">("watch:window");
const gated = makeFunctionReference<"query">("watch:gated");
const drop = makeFunctionReference<"mutation">("watch:drop");
const paged = makeFunctionReference<"query">("watch:paged");

const BODY = 200;
/** The rows of the page the `split` step splits, as `usePaginatedQuery` splits a page. */
const SPLIT = 10;
/** The older tilings the `tilings` step retains beside the newest, each another `numItems`. */
const TILINGS = 7;

type Page = {
  page: { n: number }[];
  isDone: boolean;
  continueCursor: string;
  splitCursor?: string | null;
};

type Json = Record<string, unknown>;

/**
 * The `watch` product check: {@link Cost} on one device. It holds one page of
 * `scale` rows, the deployment changes each row once, and the device waits for each change before
 * the next, so every change is its own transition. A watch must send the body of the row that
 * changed and no other: the row bytes it sent grow with the changes, not with their square.
 *
 * Then {@link Unheld}: the store thread fails to land the edits of one publication of a held
 * watch; the watch hands no error, answers the change it carried, and lands the next one's edits.
 *
 * Then {@link Refused} and Principle 3: the deployment refuses the page while it is
 * reachable, and the device writes `operations` rows of its own, each settled, so its session
 * stays busy with events while the page stays refused. A refused page is asked again only on its
 * event, as Convex's client never retries a failed query: no page read goes out until the
 * deployment answers the page again, and exactly one, the re-run that reads it whole, after.
 *
 * Then `split` ({@link Halves}, {@link Position}, {@link Unnamed}): the device holds the first half of a
 * `SPLIT`-row page, watched at `{ numItems, cursor, endCursor }` as `usePaginatedQuery` splits a
 * page, and the deployment deletes the row its `endCursor` names. Every answer after the delete is
 * the page before it or the deployment's page to that `endCursor` (`SPLIT - 1` rows, its
 * `continueCursor` the `endCursor`), or loading; never a page that is neither, nor the page before
 * once the deployment's showed.
 *
 * Then `reload` ({@link Complete}): the device holds a list's first two pages as
 * `usePaginatedQuery` does, splits the first at its `splitCursor` and lets it go, and reopens its
 * store offline, its socket down, where the hook asks the first page again and the second at the
 * first's `continueCursor`. The device then deletes two rows of the first page and inserts three
 * above it: after each, the two pages answer a gapless in-order prefix of the rows, no row in both.
 * Online again and idle ({@link Written}), they still do, the two deleted rows never back.
 *
 * Then `tilings` ({@link Complete}): one store retains `TILINGS` first pages of other `numItems`,
 * then, after the deployment inserts rows above them, a newer one; reopened offline, a first page
 * held under none of them and the page after it answer a gapless in-order prefix of the rows.
 * Then a store retains two first pages, the longer landing last; the deployment deletes a row only
 * the longer holds, and a later session watches the shorter alone, unchanged. Reopened offline, a
 * first page held under neither answers the shorter, valid through that session, never the longer,
 * and the page after it, with no copy of its own, the store's rows from the shorter's end: the
 * deleted row among them, since no copy the store holds was valid later there.
 */
export class WatchCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs, settleMs } = this.setting;
    const verdict = new Verdict(out, scale, "watch");
    const guard = setTimeout(() => verdict.fail("the watch check stalled past its guard"), guardMs);
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: scale, bytes: BODY });
    let bodies = 0;
    let bytes = 0;
    let reads = 0;
    const device = new Replica(join(stores, `watch-${run}.db`), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const request = first?.request as Json | undefined;
            if (request?.kind === "open" || request?.kind === "rerun") reads += 1;
          }
        },
        received: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type !== "Transition") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            const value = change.value as Json | undefined;
            const pages = Array.isArray(value?.pages)
              ? (value.pages as Json[])
              : value
                ? [value]
                : [];
            for (const page of pages)
              for (const row of Paged.decode((page.changes as Json[][] | undefined) ?? [])) {
                bodies += 1;
                bytes += JSON.stringify(row.fields ?? null).length;
              }
          }
        },
      },
    });
    await device.open(true);
    const args = { run, lo: 0, hi: scale };
    const stop = device.watch(window, args, () => {});
    await device.until<unknown[]>(window, args, (answer) => answer.length === scale);
    await device.idle();
    bodies = 0;
    bytes = 0;
    for (let n = 0; n < scale; n += 1) {
      const body = `changed:${n}:`.padEnd(BODY, "y");
      await hosted.mutation(bump, { run, n, body });
      await device.until<Array<{ n: number; body: string }>>(window, args, (answer) =>
        answer.some((row) => row.n === n && row.body === body),
      );
      await device.idle();
    }
    stop();
    const bodiesSent = bodies;
    const bodyBytesSent = bytes;

    let rows: Array<{ n: number; body: string }> = [];
    let landingErrors = 0;
    let woken = (): void => {};
    const kept = device.watch<Array<{ n: number; body: string }>>(
      window,
      args,
      (answer) => {
        rows = answer;
        woken();
      },
      () => {
        landingErrors += 1;
      },
    );
    const shows = async (n: number, body: string): Promise<boolean> => {
      const shown = () => rows.some((row) => row.n === n && row.body === body);
      let timer: ReturnType<typeof setTimeout> | undefined;
      const answered = await Promise.race([
        new Promise<true>((resolve) => {
          woken = () => {
            if (shown()) resolve(true);
          };
          woken();
        }),
        new Promise<false>((resolve) => (timer = setTimeout(() => resolve(false), settleMs))),
      ]);
      clearTimeout(timer);
      return answered;
    };
    await shows(scale - 1, `changed:${scale - 1}:`.padEnd(BODY, "y"));
    await device.idle();
    await device.unland(1);
    const unheldBody = "unheld:0:".padEnd(BODY, "u");
    await hosted.mutation(bump, { run, n: 0, body: unheldBody });
    const healed = await shows(0, unheldBody);
    await device.idle();
    const landingsFailed = await device.unland(0);
    const nextBody = "unheld:1:".padEnd(BODY, "u");
    await hosted.mutation(bump, { run, n: 1, body: nextBody });
    const landedAfter = await shows(1, nextBody);
    await device.idle();
    kept();

    const control = `${run}:ctl`;
    await hosted.mutation(seed, { run: control, count: 1, bytes: BODY });
    let refused = (): void => {};
    const refusal = new Promise<void>((resolve) => (refused = resolve));
    const held = device.watch(
      gated,
      args,
      () => {},
      () => refused(),
    );
    await device.until<unknown[]>(gated, args, (answer) => answer.length === scale);
    await device.idle();
    await hosted.mutation(bump, { run: control, n: 0, body: "refuse" });
    await refusal;
    reads = 0;
    const side = `${run}:side`;
    for (let n = 0; n < operations; n += 1) {
      await device.mutation(seed, { run: side, count: 1, bytes: BODY, from: n });
      await device.idle();
    }
    const readsWhileRefused = reads;
    reads = 0;
    await hosted.mutation(bump, { run: control, n: 0, body: "open" });
    await device.until<unknown[]>(gated, args, (answer) => answer.length === scale);
    await device.idle();
    const readsAfterEvent = reads;
    held();

    const split = `${run}:split`;
    await hosted.mutation(seed, { run: split, count: 2 * SPLIT, bytes: BODY });
    const first = { run: split, paginationOpts: { numItems: SPLIT, cursor: null } };
    const parent = device.watch(paged, first, () => {});
    const whole = await device.until<Page>(
      paged,
      first,
      (answer) => answer.page.length === SPLIT && !answer.isDone,
    );
    const end = whole.continueCursor;
    const half = {
      run: split,
      paginationOpts: { numItems: SPLIT / 2, cursor: null, endCursor: end },
    };
    const listed = (count: number) => Array.from({ length: count }, (_, n) => n).join(",");
    const ns = (answer: Page) => answer.page.map((row) => row.n).join(",");
    const before = listed(SPLIT);
    const after = listed(SPLIT - 1);
    let dropped = false;
    let deployed = false;
    const shown: string[] = [];
    let splitLoads = 0;
    let splitAnswers = 0;
    let splitStale = 0;
    let splitStrays = 0;
    const halved = device.watch<Page>(
      paged,
      half,
      (answer) => {
        if (!dropped) return;
        splitAnswers += 1;
        const rows = ns(answer);
        shown.push(`${answer.page.length}${answer.isDone ? " done" : ""}`);
        const at = answer.continueCursor === end && !answer.isDone;
        if (at && rows === after) deployed = true;
        else if (at && rows === before) splitStale += deployed ? 1 : 0;
        else splitStrays += 1;
      },
      undefined,
      () => {
        if (!dropped) return;
        splitLoads += 1;
        shown.push("loading");
      },
    );
    await device.until<Page>(
      paged,
      half,
      (answer) => ns(answer) === before && answer.continueCursor === end,
    );
    parent();
    await device.idle();
    dropped = true;
    await hosted.mutation(drop, { run: split, n: SPLIT - 1 });
    await device.until<Page>(paged, half, (answer) => ns(answer) === after);
    await device.idle();
    halved();

    const cut = `${run}:reload`;
    await hosted.mutation(seed, { run: cut, count: 3 * SPLIT, bytes: BODY });
    const page = (paginationOpts: Record<string, string | number | null>) => ({
      run: cut,
      paginationOpts: { numItems: SPLIT, id: 1, ...paginationOpts },
    });
    const opening = page({ cursor: null });
    const open = device.watch(paged, opening, () => {});
    const opened = await device.until<Page>(
      paged,
      opening,
      (answer) => answer.page.length === SPLIT && !answer.isDone,
    );
    const next = page({ cursor: opened.continueCursor });
    device.watch(paged, next, () => {});
    await device.until<Page>(paged, next, (answer) => answer.page.length === SPLIT);
    const at = opened.splitCursor;
    if (typeof at === "string") {
      for (const half of [
        page({ cursor: null, endCursor: at }),
        page({ cursor: at, endCursor: opened.continueCursor }),
      ]) {
        device.watch(paged, half, () => {});
        await device.until<Page>(paged, half, (answer) => answer.page.length > 0);
      }
    }
    open();
    await device.idle();
    await device.close();

    const reopened = new Replica(join(stores, `watch-${run}.db`), url);
    await reopened.open(true);
    await reopened.online(false);
    const head = page({ cursor: null });
    reopened.watch(paged, head, () => {});
    const top = await reopened.until<Page>(paged, head, (answer) => answer.page.length > 0);
    const second = page({ cursor: top.continueCursor });
    reopened.watch(paged, second, () => {});
    await reopened.until<Page>(paged, second, (answer) => answer.page.length > 0);
    const expected = Array.from({ length: 3 * SPLIT }, (_, n) => n);
    const tiles: string[] = [];
    const reloadFailures: string[] = [];
    const tiled = async (wrote: string, shown: (rows: number[]) => boolean): Promise<void> => {
      const one = await reopened.until<Page>(paged, head, (answer) =>
        shown(answer.page.map((row) => row.n)),
      );
      const two = await reopened.until<Page>(paged, second, () => true);
      const rows = [...one.page, ...two.page].map((row) => row.n);
      const prefix = expected.slice(0, rows.length);
      tiles.push(
        `${wrote}: [${one.page.map((row) => row.n).join(",")}] [${two.page.map((row) => row.n).join(",")}]`,
      );
      if (two.page.length === 0 || rows.join(",") !== prefix.join(","))
        reloadFailures.push(
          `after ${wrote}, the reloaded pages answered [${one.page.map((row) => row.n).join(",")}] and [${two.page.map((row) => row.n).join(",")}], not a prefix of [${expected.join(",")}]`,
        );
    };
    for (const n of [1, 2]) {
      await reopened.mutation(drop, { run: cut, n });
      expected.splice(expected.indexOf(n), 1);
    }
    await tiled(
      "deleting two rows of the first page offline",
      (rows) => !rows.includes(1) && !rows.includes(2),
    );
    await reopened.mutation(seed, { run: cut, count: 3, bytes: BODY, from: -3 });
    expected.unshift(-3, -2, -1);
    await tiled("inserting three rows above it offline", (rows) => rows.includes(-3));
    await reopened.online(true);
    await reopened.idle();
    await tiled("going online again", () => true);
    await reopened.close();

    const tiling = `${run}:tilings`;
    const tilings = join(stores, `watch-${run}-tilings.db`);
    await hosted.mutation(seed, { run: tiling, count: 3 * SPLIT, bytes: BODY });
    const tile = (numItems: number, id: number) => ({
      run: tiling,
      paginationOpts: { numItems, cursor: null, id },
    });
    const older = new Replica(tilings, url);
    await older.open(true);
    for (let n = 1; n <= TILINGS; n += 1) {
      const sized = tile(SPLIT + n, 1);
      older.watch(paged, sized, () => {});
      await older.until<Page>(paged, sized, (answer) => answer.page.length === SPLIT + n);
    }
    await older.idle();
    await older.close();
    await hosted.mutation(seed, { run: tiling, count: 3, bytes: BODY, from: -3 });
    const newer = new Replica(tilings, url);
    await newer.open(true);
    const newest = tile(SPLIT, 2);
    newer.watch(paged, newest, () => {});
    await newer.until<Page>(paged, newest, (answer) => answer.page[0]?.n === -3);
    await newer.idle();
    await newer.close();
    const offline = new Replica(tilings, url);
    await offline.open(true);
    await offline.online(false);
    const unheld = tile(SPLIT, 3);
    offline.watch(paged, unheld, () => {});
    const front = await offline.until<Page>(paged, unheld, (answer) => answer.page.length > 0);
    const rest = {
      run: tiling,
      paginationOpts: { numItems: SPLIT, cursor: front.continueCursor, id: 4 },
    };
    offline.watch(paged, rest, () => {});
    const behind = await offline.until<Page>(paged, rest, () => true);
    await offline.close();
    const tiledRows = [...front.page, ...behind.page].map((row) => row.n);
    const tiledShown = `[${front.page.map((row) => row.n).join(",")}] [${behind.page.map((row) => row.n).join(",")}]`;
    const lived = `${run}:lived`;
    const livedStore = join(stores, `watch-${run}-lived.db`);
    await hosted.mutation(seed, { run: lived, count: 3 * SPLIT, bytes: BODY });
    const livedTile = (numItems: number, id: number) => ({
      run: lived,
      paginationOpts: { numItems, cursor: null, id },
    });
    const short = livedTile(SPLIT, 1);
    const long = livedTile(2 * SPLIT, 2);
    const both = new Replica(livedStore, url);
    await both.open(true);
    for (const [sized, rows] of [
      [short, SPLIT],
      [long, 2 * SPLIT],
    ] as const) {
      both.watch(paged, sized, () => {});
      await both.until<Page>(paged, sized, (answer) => answer.page.length === rows);
    }
    await both.idle();
    await both.close();
    await hosted.mutation(drop, { run: lived, n: SPLIT + SPLIT / 2 });
    const alone = new Replica(livedStore, url);
    await alone.open(true);
    alone.watch(paged, short, () => {});
    await alone.until<Page>(paged, short, (answer) => answer.page.length === SPLIT);
    await alone.idle();
    await alone.close();
    const livedOffline = new Replica(livedStore, url);
    await livedOffline.open(true);
    await livedOffline.online(false);
    const fresh = livedTile(SPLIT, 3);
    livedOffline.watch(paged, fresh, () => {});
    const livedFront = await livedOffline.until<Page>(
      paged,
      fresh,
      (answer) => answer.page.length > 0,
    );
    const past = {
      run: lived,
      paginationOpts: { numItems: SPLIT, cursor: livedFront.continueCursor, id: 4 },
    };
    livedOffline.watch(paged, past, () => {});
    const livedNext = await livedOffline.until<Page>(
      paged,
      past,
      (answer) => answer.page.length > 0,
    );
    await livedOffline.close();
    const livedShown = livedFront.page.map((row) => row.n).join(",");
    const livedPast = livedNext.page.map((row) => row.n).join(",");
    const livedFailures = [
      ...(livedShown === Array.from({ length: SPLIT }, (_, n) => n).join(",")
        ? []
        : [
            `a page with no copy of its own answered [${livedShown}], not the first ${SPLIT} rows of the tiling a later session held unchanged`,
          ]),
      ...(livedPast === Array.from({ length: SPLIT }, (_, n) => SPLIT + n).join(",")
        ? []
        : [
            `the page after it, with no copy of its own, answered [${livedPast}], not the store's next ${SPLIT} rows`,
          ]),
    ];
    const tiledFailures =
      behind.page.length > 0 && tiledRows.join(",") === tiledRows.map((_, n) => n - 3).join(",")
        ? []
        : [
            `with ${TILINGS + 1} tilings retained, the reloaded pages answered ${tiledShown}, not a prefix of the rows from -3`,
          ];
    clearTimeout(guard);
    const failures = [
      ...(landingsFailed === 1 ? [] : [`the bench failed ${landingsFailed} landings, not 1`]),
      ...(landingErrors === 0
        ? []
        : [`a watch whose landing failed handed ${landingErrors} errors`]),
      ...(healed ? [] : ["a watch whose landing failed never answered the change it carried"]),
      ...(landedAfter
        ? []
        : ["a watch whose landing failed never answered the next change's edits"]),
      ...(readsWhileRefused === 0
        ? []
        : [`a refused page was read ${readsWhileRefused} times before its event`]),
      ...(readsAfterEvent === 1
        ? []
        : [`a refused page was read ${readsAfterEvent} times after its event, not once`]),
      ...(splitStrays === 0
        ? []
        : [
            `a split half answered ${splitStrays} pages that are no copy of it (${shown.join(" | ")})`,
          ]),
      ...(splitStale === 0
        ? []
        : [
            `a split half answered its page before the delete ${splitStale} times after the deployment's`,
          ]),
      ...(deployed ? [] : ["a split half never answered the deployment's page"]),
      ...(typeof at === "string" ? [] : ["the reloaded list's first page answered no splitCursor"]),
      ...reloadFailures,
      ...tiledFailures,
      ...livedFailures,
    ];
    const report = {
      browser: "node",
      rows: [],
      scale,
      body: BODY,
      changes: scale,
      bodiesSent,
      bodyBytesSent,
      unheld: { landingsFailed, landingErrors, healed, landedAfter },
      refusedWrites: operations,
      readsWhileRefused,
      readsAfterEvent,
      split: {
        rows: SPLIT,
        answers: splitAnswers,
        loads: splitLoads,
        stale: splitStale,
        strays: splitStrays,
        shown,
      },
      reload: { split: typeof at === "string", tiles },
      tilings: { retained: TILINGS + 1, shown: tiledShown, lived: livedShown, past: livedPast },
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.watch.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    if (failures.length > 0) {
      console.error(`check watch: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}
