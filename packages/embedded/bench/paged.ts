import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { SignIn } from "../../../demos/notes/lib/signin";
import { Replica } from "./linear/replica";
import { Hop } from "./reload";
import { type Json, record } from "./runner/json.ts";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { CatchUp, Held, Order } from "../../../docs/spec/sync/pages.yaml";
import type { Spent } from "../../../docs/spec/queries/pagination.yaml";
import type { Partition } from "../../../docs/spec/sync/auth/partitions.yaml";
import type { Joined, Parked, Snapshot } from "../../../docs/spec/fields/feeds.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const paged = makeFunctionReference<"query">("watch:paged");
const wrapped = makeFunctionReference<"query">("watch:wrapped");
const gated = makeFunctionReference<"query">("watch:gated");
const windowed = makeFunctionReference<"query">("watch:window");
const pointed = makeFunctionReference<"query">("watch:points");
const store = makeFunctionReference<"mutation">("attachments:store");
const stored = makeFunctionReference<"query">("attachments:list");
const mark = makeFunctionReference<"mutation">("sequencer:mark");
const standing = makeFunctionReference<"query">("sequencer:standing");
const create = makeFunctionReference<"mutation">("notes:create");
const text = makeFunctionReference<"query">("notes:text");
const titled = makeFunctionReference<"query">("titles:paged");
const kept = makeFunctionReference<"query">("titles:kept");
const staged = makeFunctionReference<"mutation">("titles:stagedSearch");
const titles = makeFunctionReference<"mutation">("titles:seedMany");
const titleIds = makeFunctionReference<"query">("titles:ids");
const retype = makeFunctionReference<"mutation">("titles:edit");
const paper = makeFunctionReference<"mutation">("papers:create");
const blocks = makeFunctionReference<"mutation">("papers:seed");
const bold = makeFunctionReference<"mutation">("papers:bold");
const paragraphs = makeFunctionReference<"query">("papers:page");

/** What the far device's hop delays each frame by, each way. */
const LAG = 150;
/** Rows a seed mutation writes, within Convex's writes a transaction. */
const SEED = 500;
/** `paged`'s rows a page, and each row's body, so a page is about 750 KB as a Ledger list's is. */
const PAGE = 500;
const BODY = 1500;
/** `persisted`'s held queries' body: small, as the count of queries is what it measures. */
const SMALL = 40;
/** `paged`'s whole list: a 2,000-block note's rows, a block's line each, read 64 a page. */
const WHOLE = 2000;
const LINE = 120;
const NOTE = 64;
const TITLES = 100;
const KEPT = 3;
const IDLE = 16;
const IDLE_BODY = 1_040_000;
const WORDS =
  "the quick brown fox jumps over a lazy dog while notes sync offline and merge later".split(" ");
/** Block `n` of the notes demo's 2,000-block note: ten words, bold over its first four on every third. */
const block = (n: number) =>
  `${n}: ${Array.from({ length: 10 }, (_, k) => WORDS[(n * 7 + k * 3) % WORDS.length]).join(" ")}`;
/** The rows a page of `persisted`'s paginated list holds. */
const LISTED = 40;
/**
 * `priority`'s held paginated lists, their rows a page at most, and the pages each list holds at
 * least: `scale` rows make as many pages as a Ledger workspace holds, loaded as several lists at
 * once, and a smaller scale makes smaller pages, so every scale pages each list past its first.
 */
const CHAINS = 24;
const HELD = 25;
const PAGES = 9;

type Page = { page: { n: number; title?: string }[]; isDone: boolean; continueCursor: string };

/**
 * The page-protocol counts: what a held paged query and a store holding many pages cost on the
 * wire, against the private backend `run.ts --venue backend` deployed the bench's application to,
 * one device on the addon in this process.
 *
 * - `paged`: the device holds `scale` rows of `watch:paged` in pages of `PAGE`, each page watched
 *   from the previous page's cursor as a paginated list loads them, and as many of `watch:wrapped`,
 *   whose items wrap their rows. Each page's rows cross the wire once ({@link Held}):
 *   the report counts every `embedded:pull` open by the page it opens, the opens whose answer
 *   carried rows (a replica's first open, made before it holds a grant, is answered closed),
 *   whether it carried a pinned `end`, and the bytes its answers carried. It then opens the
 *   queries a note's screen subscribes together and counts the page reads and holds they cost,
 *   and loads a note's 2,000 blocks a page at a time, plain, as texts ({@link Snapshot}) and as the
 *   notes demo's blocks (a rich text and a children order each, every third bolded),
 *   counting each page's requests and time; the far device's texts are a note of its own, so no
 *   feed it runs is Convex's cached answer to the near device's.
 * - `persisted`: the device holds `scale` queries (`watch:gated`, each a row of its own and the
 *   control row every one reads) and three pages of a paginated list, closes, the deployment
 *   rewrites the control row, and the device opens online again, signing in as it does: its
 *   restored pages' watches all answer, each owing an `ack`. A mutation, a held query, a query it
 *   holds no page of and a new pagination session of the list each answer within the settle
 *   bound (Principle 4: a query never waits behind the pages' catch-up but for its own data), and
 *   the report counts the `ack`s and their round trips.
 * - `resumed`: the device holds `paged`'s two lists and a 2,000-row list of texts, closes, and
 *   opens again as an application starts, loading each list page by page from the cursors it
 *   answers, twice, then once more after the deployment restarts, its query cache empty:
 *   unchanged, no row body crosses the wire ({@link CatchUp}), each held page is watched once and
 *   no feed or open is asked ({@link Parked}, {@link Joined}), and so does a second device
 *   holding `paged`'s 2,000-block note, reopened once and then cold; with 1% of each list's rows
 *   rewritten meanwhile, only those. Each reopen's span is in the report's `windows`, so the
 *   backend's runs over it are counted apart. The first title of the texts list is typed into by
 *   the deployment after the unchanged reopen and again while the device is closed, and once more
 *   after the changed reopen: each
 *   edit shows on the device ({@link Parked}). It then loads `paged`'s 2,000-block note too and signs in as a user of its own, whose partition reads them whole, closes,
 *   opens, signs out and signs in again as an application's login does: neither partition it
 *   held receives a row body ({@link Partition}). The report holds each phase's
 *   counts.
 * - `priority`: the device holds `scale` rows as `CHAINS` paginated lists of at most `HELD` rows
 *   a page and at least `PAGES` pages, each loading its next page from the cursor the one before
 *   answered, all at once, while the deployment rewrites held rows. Once every list holds its
 *   first page, a replicated query's first page, a replicated and a plain mutation, a plain query
 *   and a second first page are each issued and timed, each once the next page of every list it
 *   releases is on the wire, and the page requests sent while each waited are counted: no page
 *   request of the hold goes before a first page's read ({@link Order}).
 *
 * It writes `PREFIX.backend.SCALE.WORKLOAD.json` and exits 1 when red.
 */
export class PagedCheck {
  constructor(
    private readonly setting: Setting,
    private readonly workload: string,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, this.workload);
    let stage = "seed";
    const guard = setTimeout(
      () =>
        verdict.fail(
          `${this.workload} stalled past its guard at ${stage}: ${JSON.stringify(device.state())} ${JSON.stringify(wire.report())}`,
        ),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const bytes = this.workload === "persisted" ? SMALL : BODY;
    /** Seeds `count` rows of `into` from `from`. */
    const seeded = async (into: string, count: number, from = 0, size = bytes) => {
      for (let at = from; at < from + count; at += SEED) {
        const args = { run: into, count: Math.min(SEED, from + count - at), bytes: size, from: at };
        // The local backend writes at most 4 MiB a second: a seed past it waits out the second.
        while (
          await hosted.mutation(seed, args).then(
            () => false,
            (error: unknown) => {
              if (String(error).includes("TooManyWrites")) return true;
              throw error;
            },
          )
        )
          await new Promise((resolve) => setTimeout(resolve, 1000));
      }
    };
    // Each paged query reads rows of its own, so neither finds the other's on the device.
    const runs = { paged: run, wrapped: `${run}:wrapped`, titled: `${run}:titled` };
    const chains = Array.from({ length: CHAINS }, (_, k) => `${run}:chain${k}`);
    if (this.workload === "priority") {
      for (const chain of chains) await seeded(chain, Math.ceil(scale / CHAINS));
      await seeded(run, 2);
    } else await seeded(run, scale);
    if (this.workload === "paged" || this.workload === "resumed") await seeded(runs.wrapped, scale);
    if (this.workload === "resumed") {
      const title = "x".repeat(LINE);
      for (let from = 0; from < WHOLE; from += TITLES)
        await hosted.mutation(titles, { run: runs.titled, n: TITLES, title, from });
    }
    if (this.workload === "paged") {
      await seeded(`${run}:whole`, WHOLE, 0, LINE);
      const title = "x".repeat(LINE);
      for (const into of [`${run}:titles`, `${run}:fartitles`])
        for (let from = 0; from < WHOLE; from += TITLES)
          await hosted.mutation(titles, { run: into, n: TITLES, title, from });
    }
    let note = "";
    if (this.workload === "paged" || this.workload === "resumed") {
      note = String(await hosted.mutation(paper, { run: `${run}:note` }));
      for (let from = 0; from < WHOLE; from += TITLES) {
        const ids: string[] = await hosted.mutation(blocks, {
          paper: note,
          texts: Array.from({ length: TITLES }, (_, k) => block(from + k)),
        });
        await hosted.mutation(bold, { ids: ids.filter((_, k) => (from + k) % 3 === 0) });
      }
    }
    await hosted.mutation(seed, { run: `${run}:ctl`, count: 1, bytes: SMALL });
    const wire = new Wire();
    const device = new Replica(join(stores, `${this.workload}-${run}.db`), url, {
      taps: { sent: (text) => wire.sent(text), received: (text) => wire.received(text) },
    });
    const failures: string[] = [];
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const started = performance.now();
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined)
        failures.push(
          `${what}: no answer within ${settleMs} ms, the latest tick ${JSON.stringify(
            device.latest.get("remote.tick"),
          )}, the connection ${JSON.stringify(device.state())}`,
        );
      else wire.note(`${what} ms`, Math.round(performance.now() - started));
      return answer?.value;
    };
    let phases: Json = {};
    /** Each reopen's span, in epoch seconds, for what the backend ran over it. */
    const windows: Record<string, [number, number]> = {};
    stage = "open";
    await device.open(true);
    /** Loads each list page by page as a mounted paginated list does, each page from the cursor the one before answered. */
    const load = async (phase: string, on = device, noted = false) => {
      for (const [name, query, numItems, list] of noted
        ? ([["noted", paragraphs, NOTE, { paper: note }]] as const)
        : ([
            ["paged", paged, PAGE, { run: runs.paged }],
            ["wrapped", wrapped, PAGE, { run: runs.wrapped }],
            ...(this.workload === "resumed"
              ? ([["titled", titled, NOTE, { run: runs.titled }]] as const)
              : []),
          ] as const)) {
        let cursor: string | null = null;
        for (let k = 0; ; k += 1) {
          stage = `${phase}${name} page ${k}`;
          const args: Record<string, Value> = { ...list, paginationOpts: { numItems, cursor } };
          on.watch(query, args, () => {});
          const answer: Page | undefined = await bounded(
            stage,
            on.until<Page>(query, args, (page) => page.page.length > 0 || page.isDone),
          );
          if (answer === undefined || answer.isDone) break;
          cursor = answer.continueCursor;
        }
        stage = `${phase}${name} idle`;
        await bounded(stage, on.idle());
      }
    };
    if (this.workload === "paged") {
      await load("");
      const opens = wire.opens();
      for (const [page, held] of Object.entries(opens))
        if (held.carried !== 1)
          failures.push(`page ${page} carried its rows ${held.carried} times`);
      const local = await PagedCheck.opened(device, wire, run, bounded);
      // The same open over a network 150 ms each way, as a phone far from its deployment.
      const hop = new Hop(new URL(url), LAG, LAG);
      const via = await hop.open();
      const far = new Wire();
      const remote = new Replica(join(stores, `paged-far-${run}.db`), via, {
        taps: { sent: (text) => far.sent(text), received: (text) => far.received(text) },
      });
      stage = "far open";
      await remote.open(true);
      const lagged = await PagedCheck.opened(remote, far, run, bounded);
      stage = "whole list";
      const whole = await PagedCheck.whole(device, wire, paged, { run: `${run}:whole` }, bounded);
      stage = "far whole list";
      const farWhole = await PagedCheck.whole(remote, far, paged, { run: `${run}:whole` }, bounded);
      stage = "fielded list";
      const fielded = await PagedCheck.whole(
        device,
        wire,
        titled,
        { run: `${run}:titles` },
        bounded,
      );
      stage = "second fielded list";
      const predictedBefore = wire.noted("opens predicted");
      const secondFrom = Date.now() / 1000;
      const second = await PagedCheck.whole(
        device,
        wire,
        titled,
        { run: `${run}:fartitles` },
        bounded,
      );
      windows["second fielded list"] = [secondFrom, Date.now() / 1000];
      const predictedOpens = wire.noted("opens predicted") - predictedBefore;
      if (predictedOpens === 0)
        failures.push("the second fielded list's first open carried no prediction");
      stage = "far fielded list";
      const farFielded = await PagedCheck.whole(
        remote,
        far,
        titled,
        { run: `${run}:fartitles` },
        bounded,
      );
      stage = "block list";
      const noted = await PagedCheck.whole(device, wire, paragraphs, { paper: note }, bounded);
      stage = "text opens";
      const readings: Json[] = [];
      for (const id of [await hosted.mutation(create, {}), await hosted.mutation(create, {})]) {
        const before = wire.noted("opens predicted");
        const opens = wire.noted("opens");
        await bounded(
          "text open",
          device.until<unknown>(text, { id }, (found) => found !== undefined),
        );
        readings.push({
          opens: wire.noted("opens") - opens,
          predicted: wire.noted("opens predicted") - before,
        });
      }
      const together = [await hosted.mutation(create, {}), await hosted.mutation(create, {})];
      const togetherBefore = far.noted("opens predicted");
      await bounded(
        "concurrent text opens",
        Promise.all(
          together.map((id) => remote.until<unknown>(text, { id }, (found) => found !== undefined)),
        ),
      );
      readings.push({
        concurrent: together.length,
        predicted: far.noted("opens predicted") - togetherBefore,
      });
      if (readings[1] !== undefined && record(readings[1]) && readings[1].predicted === 0)
        failures.push("the second text open carried no prediction");
      await remote.close();
      hop.close();
      stage = "pinned page";
      const pinned = await PagedCheck.pinned(device, hosted, run, bounded, failures);
      phases = {
        "text opens": readings,
        "note open": local,
        [`note open, ${LAG} ms each way`]: lagged,
        "whole list": whole,
        [`whole list, ${LAG} ms each way`]: farWhole,
        "fielded list": fielded,
        "second fielded list": { ...second, "opens predicted": predictedOpens },
        [`fielded list, ${LAG} ms each way`]: farFielded,
        "block list": noted,
        "pinned page": pinned,
      };
    } else if (this.workload === "resumed") {
      await load("");
      const hold = wire.report();
      // The note's blocks on a device of their own: the partitions below are the lists'.
      const blocked = new Wire();
      const noter = new Replica(join(stores, `resumed-noted-${run}.db`), url, {
        taps: { sent: (text) => blocked.sent(text), received: (text) => blocked.received(text) },
      });
      await noter.open(true);
      await load("", noter, true);
      const reopen = async (
        phase: string,
        cold = false,
        on = device,
        tap = wire,
      ): Promise<Json> => {
        tap.closed();
        await on.close();
        if (cold) {
          stage = `${phase} restart`;
          await PagedCheck.restarted();
        }
        tap.reset();
        stage = `${phase} reopen`;
        const first = Date.now() / 1000;
        await on.open(true);
        await load(`${phase} `, on, on === noter);
        await bounded(`${phase} settled`, on.idle());
        windows[phase] = [first, Date.now() / 1000];
        const report = tap.report();
        const counts = record(report) && record(report.counts) ? report.counts : {};
        const asked = (kind: string) => (typeof counts[kind] === "number" ? counts[kind] : 0);
        if (phase !== "changed" && asked("add embedded:pull feed") + asked("opens") > 0)
          failures.push(
            `a ${phase} reopen asked ${asked("add embedded:pull feed")} feeds and ${asked("opens")} opens`,
          );
        if (asked("distinct watches") !== asked("add embedded:pull watch"))
          failures.push(
            `a ${phase} reopen watched ${asked("distinct watches")} pages in ${asked("add embedded:pull watch")} watches`,
          );
        return report;
      };
      const unchanged = await reopen("unchanged");
      const warm = await reopen("warm");
      await noter.close();
      const cold = await reopen("cold", true);
      const bodies = (report: Json) =>
        record(report) && record(report.counts) && typeof report.counts["row bodies"] === "number"
          ? report.counts["row bodies"]
          : 0;
      for (const [phase, report] of [
        ["an unchanged", unchanged],
        ["a warm", warm],
        ["a cold", cold],
      ] as const)
        if (bodies(report) > 0)
          failures.push(`${phase} reopen received ${bodies(report)} row bodies`);
      const anew =
        record(unchanged) &&
        record(unchanged.counts) &&
        typeof unchanged.counts["feed fields asked anew"] === "number"
          ? unchanged.counts["feed fields asked anew"]
          : 0;
      if (anew > 0)
        failures.push(`an unchanged reopen asked ${anew} fields in feeds it never held`);
      const first = { run: runs.titled, paginationOpts: { numItems: NOTE, cursor: null } };
      const head = (await hosted.query(titleIds, { run: runs.titled, count: 1 }))[0];
      const typed = async (text: string) => {
        await hosted.mutation(retype, { id: head.id, pos: 0, remove: 0, text });
        stage = `field shows ${text}`;
        await bounded(
          stage,
          device.until<Page>(
            titled,
            first,
            (page) => page.page[0]?.title?.startsWith(text) === true,
          ),
        );
      };
      await typed("live-");
      await device.close();
      await hosted.mutation(retype, { id: head.id, pos: 0, remove: 0, text: "closed-" });
      const changed = Math.max(1, Math.floor(scale / 100));
      for (const name of ["paged", "wrapped"] as const)
        for (let k = 0; k < changed; k += 1)
          await hosted.mutation(bump, {
            run: runs[name],
            n: Math.floor((k * scale) / changed),
            body: `changed ${k}`,
          });
      const reblocked = await reopen("blocks", false, noter, blocked);
      const blocks = await reopen("blocks cold", true, noter, blocked);
      await noter.close();
      for (const [phase, report] of [
        ["a blocks", reblocked],
        ["a blocks cold", blocks],
      ] as const)
        if (bodies(report) > 0)
          failures.push(`${phase} reopen received ${bodies(report)} row bodies`);
      const moved = await reopen("changed");
      stage = "field moved while closed";
      await bounded(
        stage,
        device.until<Page>(
          titled,
          first,
          (page) => page.page[0]?.title?.startsWith("closed-live-") === true,
        ),
      );
      await typed("after-");
      if (bodies(moved) > 2 * changed + 1)
        failures.push(
          `a reopen after ${2 * changed + 1} rows changed received ${bodies(moved)} row bodies`,
        );
      // As an application that signs in on start: a partition of its own, then, reopened, the
      // signed-out partition the device held first and the signed-in one again.
      await load("", device, true);
      const signIn = new SignIn(`resumed-${run}`);
      const signedIn = () =>
        new Promise<boolean>((admitted) =>
          device.auth(
            async () => await signIn.token(performance.timeOrigin + performance.now()),
            admitted,
          ),
        );
      wire.reset();
      stage = "signin";
      if (!(await signedIn())) failures.push("signin: the deployment did not admit the token");
      await load("signed in ");
      await load("signed in ", device, true);
      const fresh = wire.report();
      await device.close();
      wire.reset();
      stage = "signed out reopen";
      await device.open(true);
      device.signOut();
      await load("signed out ");
      await load("signed out ", device, true);
      const out = wire.report();
      wire.reset();
      stage = "signin again";
      if (!(await signedIn()))
        failures.push("signin again: the deployment did not admit the token");
      await load("signed in again ");
      await load("signed in again ", device, true);
      const again = wire.report();
      // The user who leaves stores a file in a row the next user's list also reads.
      stage = "stored";
      const file = new Uint8Array(1024);
      crypto.getRandomValues(file);
      await device.mutation(store, { run, n: 0, bytes: file.buffer, type: "image/png" });
      await bounded(stage, device.idle());
      for (const [phase, report] of [
        ["signed out", out],
        ["signed in again", again],
      ] as const)
        if (bodies(report) > 0)
          failures.push(`a ${phase} reopen received ${bodies(report)} row bodies`);
      // As a login screen after a handoff: the store opened as the user who left, signed out, and
      // another user signs in, whose partition reads the lists whole.
      await device.close();
      wire.reset();
      stage = "relogin reopen";
      await device.open(true);
      device.signOut();
      const other = new SignIn(`resumed-${run}-other`);
      stage = "relogin";
      const admitted = await bounded(
        stage,
        new Promise<boolean>((changed) =>
          device.auth(
            async () => await other.token(performance.timeOrigin + performance.now()),
            changed,
          ),
        ),
      );
      if (admitted !== true) failures.push("relogin: the other user was not admitted");
      await load("relogin ");
      stage = "relogin list";
      await bounded(
        stage,
        device.until<{ n: number; file: string | null }[]>(stored, { run }, (rows) =>
          rows.some((row) => row.n === 0 && row.file !== null),
        ),
      );
      stage = "relogin idle";
      await bounded(stage, device.idle());
      const relogin = wire.report();
      wire.reset();
      phases = {
        hold,
        unchanged,
        warm,
        cold,
        reblocked,
        blocks,
        changed: moved,
        fresh,
        out,
        again,
        relogin,
      };
    } else if (this.workload === "priority") {
      const perChain = Math.ceil(scale / CHAINS);
      const rows = Math.min(HELD, Math.ceil(perChain / PAGES));
      const pages = Math.ceil(perChain / rows);
      const entries = CHAINS * pages;
      let landed = 0;
      let paging: () => void = () => {};
      // The calls go once every list holds its first page, past the first pages that open with
      // the calls' own, and each releases one more page of every list: the hold's later pages are
      // on the wire as each call goes, however long the calls before it took.
      const pagingAt = CHAINS;
      let allowed = 1;
      let release: () => void = () => {};
      let released = new Promise<void>((resolve) => {
        release = resolve;
      });
      const allow = (more: number) => {
        allowed += more;
        release();
        released = new Promise<void>((resolve) => {
          release = resolve;
        });
      };
      const begun = new Promise<void>((resolve) => {
        paging = resolve;
      });
      stage = "hold";
      // Each list loads page by page from the cursor the page before answered, all at once.
      const held = Promise.all(
        chains.map(async (chain) => {
          let cursor: string | null = null;
          for (let holds = 0; ;) {
            while (holds >= allowed) await released;
            const args: Record<string, Value> = {
              run: chain,
              paginationOpts: { numItems: rows, cursor },
            };
            device.watch(paged, args, () => {});
            const page: Page = await device.until<Page>(
              paged,
              args,
              (answer) => answer.page.length > 0 || answer.isDone,
            );
            if (page.page.length > 0) {
              landed += 1;
              holds += 1;
            }
            if (landed === pagingAt) paging();
            if (page.isDone) return;
            cursor = page.continueCursor;
          }
        }),
      );
      let churning = true;
      const churn = (async () => {
        for (let k = 0; churning; k += 1)
          await hosted.mutation(bump, {
            run: chains[k % CHAINS] ?? run,
            n: (k * 37) % perChain,
            body: `churn ${k}`,
          });
      })();
      stage = "paging";
      await bounded(stage, begun);
      const calls: Record<string, Json> = {};
      /**
       * Times `call`, issued while the hold runs, and counts the page requests sent while it
       * waited, and those sent before its first page's read.
       */
      const timed = async (name: string, own: number, call: () => Promise<unknown>) => {
        stage = `${name} paging`;
        const asking = wire.next();
        allow(1);
        await bounded(stage, asking);
        stage = name;
        const before = wire.asked();
        const from = wire.sequenced();
        const started = performance.now();
        const answered = await bounded(
          name,
          call().then(() => true),
        );
        const ms = Math.round(performance.now() - started);
        const asked = wire.asked(before);
        const sent = Object.values(asked).reduce((sum, count) => sum + count, 0);
        const ahead = own > 0 ? wire.ahead(from, "watch:gated") : 0;
        calls[name] = { ms, asked, others: sent - own, ahead, landed, entries };
        if (answered === true && landed === entries)
          failures.push(`${name}: the hold had ended when it answered, so it measured no wait`);
        if (ahead > 0) failures.push(`${name}: ${ahead} page requests of the hold went before it`);
      };
      await timed("query", 2, () => device.query(gated, { run, lo: 0, hi: 1 }));
      await timed("replicated mutation", 0, () =>
        device.mutation(bump, { run, n: 1, body: "interactive" }),
      );
      await timed("hosted mutation", 0, () => device.mutation(mark, {}));
      await timed("hosted query", 0, () => device.query(standing, {}));
      await timed("second query", 2, () => device.query(gated, { run, lo: 1, hi: 2 }));
      allow(Infinity);
      churning = false;
      await churn;
      stage = "held";
      await bounded(stage, held);
      stage = "idle";
      await bounded(stage, device.idle());
      phases = calls;
    } else {
      const window = (n: number) => ({ run, lo: n, hi: n + 1 });
      const signIn = new SignIn(`persisted-${run}`);
      const auth = () =>
        new Promise<boolean>((admitted) =>
          device.auth(
            async () => await signIn.token(performance.timeOrigin + performance.now()),
            admitted,
          ),
        );
      stage = "signin";
      if (!(await auth())) failures.push("signin: the deployment did not admit the token");
      /** Page `cursor` of a paginated list whose items wrap their rows, in pagination session `id`. */
      const listed = (id: number, cursor: string | null) => ({
        run,
        paginationOpts: { numItems: LISTED, cursor, id },
      });
      stage = "hold";
      for (let n = 0; n < scale; n += 1) {
        device.watch(gated, window(n), () => {});
        await device.until<unknown[]>(gated, window(n), (rows) => rows.length === 1);
      }
      let cursor: string | null = null;
      for (let k = 0; k < 3; k += 1) {
        device.watch(wrapped, listed(1, cursor), () => {});
        const page: Page = await device.until<Page>(
          wrapped,
          listed(1, cursor),
          (held) => !held.isDone,
        );
        cursor = page.continueCursor;
      }
      await device.idle();
      stage = "closed";
      await device.close();
      await hosted.mutation(bump, { run: `${run}:ctl`, n: 0, body: "changed" });
      wire.reset();
      stage = "reopen";
      // As an application starts: it signs in at once and asks its queries before the deployment
      // has admitted the token.
      await device.open(true);
      const admitted = auth();
      stage = "held query";
      const written = bounded("mutation", device.mutation(bump, { run, n: 1, body: "signed in" }));
      const held = bounded(stage, device.query(gated, window(0)));
      const unheld = bounded("unheld query", device.query(gated, window(scale)));
      // As a paginated list mounted again starts a new pagination session: a new subscription.
      const list = bounded("new list", device.query(wrapped, listed(2, null)));
      await held;
      await unheld;
      await list;
      await written;
      stage = "admitted";
      await bounded(stage, admitted);
      stage = "new watch";
      await seeded(run, 1, scale + 1);
      await bounded(
        stage,
        device.until<unknown[]>(gated, window(scale + 1), (rows) => rows.length === 1),
      );
      stage = "idle";
      await bounded(stage, device.idle());
    }
    await device.close();
    clearTimeout(guard);
    const report = {
      browser: "node",
      rows: [],
      scale,
      workload: this.workload,
      ...wire.report(),
      phases,
      windows,
      check: { pass: failures.length === 0, failures },
    };
    console.log(JSON.stringify(report));
    if (out !== undefined) {
      const file = `${out}.backend.${scale}.${this.workload}.json`;
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, JSON.stringify(report, null, 2));
    }
    if (failures.length > 0) verdict.fail(failures.join("; "));
  }

  /**
   * Loads `WHOLE` rows of the list `query` reads at `list` as a note's body loads its blocks:
   * `NOTE` a page, each later page
   * watched from the `continueCursor` of the page before the moment that page answers. Counts the
   * page requests sent and the milliseconds from each page's watch to its answer, by page.
   */
  /** Asks `run.ts`, which runs the backend, to restart it, so Convex's query cache is empty. */
  private static async restarted(): Promise<void> {
    const send = process.send?.bind(process);
    if (send === undefined) throw new Error("resumed needs run.ts's channel to the backend");
    await new Promise<void>((resolve, reject) => {
      process.once("message", (answer: unknown) =>
        record(answer) && answer.restarted === true
          ? resolve()
          : reject(new Error("the backend did not restart")),
      );
      send({ restart: true });
    });
  }

  private static async whole(
    device: Replica,
    wire: Wire,
    query: typeof paged,
    list: Record<string, Value>,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Json> {
    await bounded("whole list idle", device.idle());
    const before = wire.asked();
    const started = performance.now();
    const each: { ms: number; asked: Record<string, number> }[] = [];
    let cursor: string | null = null;
    for (;;) {
      const asked = wire.asked();
      const at = performance.now();
      const args: Record<string, Value> = { ...list, paginationOpts: { numItems: NOTE, cursor } };
      device.watch(query, args, () => {});
      const answer: Page | undefined = await bounded(
        "whole list page",
        device.until<Page>(query, args, (page) => page.page.length > 0 || page.isDone),
      );
      each.push({ ms: Math.round(performance.now() - at), asked: wire.asked(asked) });
      if (answer === undefined || answer.isDone) break;
      cursor = answer.continueCursor;
    }
    const ms = Math.round(performance.now() - started);
    const later = each.slice(1);
    const median = (values: number[]) => values.sort((a, b) => a - b)[values.length >> 1] ?? 0;
    const sum = (page: { asked: Record<string, number> }) =>
      Object.values(page.asked).reduce((total, count) => total + count, 0);
    return {
      pages: each.length,
      ms,
      "first page ms": each[0]?.ms ?? 0,
      "later page ms, median": median(later.map((page) => page.ms)),
      "page requests a later page, median": median(later.map(sum)),
      asked: wire.asked(before),
      each,
    };
  }

  /** {@link Spent}: `IDLE` filtered-out rows of `IDLE_BODY` bytes staged ahead of a held page's kept rows. */
  private static async pinned(
    device: Replica,
    hosted: ConvexHttpClient,
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
    failures: string[],
  ): Promise<Json> {
    const into = `${run}:pinned`;
    await hosted.mutation(titles, { run: into, n: KEPT, title: "kept" });
    const args = { run: into, paginationOpts: { numItems: KEPT - 1, cursor: null } };
    device.watch(kept, args, () => {});
    await bounded(
      "pinned page held",
      device.until<Page>(kept, args, (page) => page.page.length === KEPT - 1 && !page.isDone),
    );
    const last = (await hosted.query(titleIds, { run: into, count: 2 }))[1];
    for (let at = 0; at < IDLE; at += 4)
      while (
        await hosted
          .mutation(staged, { run: into, query: "", staged: 4, size: IDLE_BODY, search: false })
          .then(
            () => false,
            (error: unknown) => {
              if (String(error).includes("TooManyWrites")) return true;
              throw error;
            },
          )
      )
        await new Promise((resolve) => setTimeout(resolve, 1000));
    await hosted.mutation(retype, { id: last.id, pos: 0, remove: 0, text: "pinned-" });
    const shown = await bounded(
      "pinned page after the filtered rows",
      device.until<Page>(
        kept,
        args,
        (page) =>
          page.page.length === KEPT - 1 &&
          page.page[KEPT - 2]?.title?.startsWith("pinned-") === true,
      ),
    );
    if (shown === undefined) failures.push("the pinned page did not show its last row's edit");
    return { kept: KEPT, idle: IDLE, "idle body bytes": IDLE_BODY };
  }

  /**
   * Opens what a note's screen subscribes in one render, as the notes demo's document does (its
   * row, outline, first page of blocks, meta and review): five queries the device holds no page
   * of, each answered once its page lands. Counts the page reads and holds sent until every one
   * answered, each a round trip of the lane's one request on the wire ({@link Order}).
   */
  private static async opened(
    device: Replica,
    wire: Wire,
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Json> {
    await bounded("note open idle", device.idle());
    const before = wire.asked();
    const started = performance.now();
    const at = (wait: Promise<unknown>) => wait.then(() => Math.round(performance.now() - started));
    const answered = [
      at(device.until<unknown[]>(windowed, { run, lo: 0, hi: 1 }, (rows) => rows.length === 1)),
      at(device.until<number>(pointed, { run, count: 3 }, (found) => found === 3)),
      at(
        device.until<Page>(
          paged,
          { run, paginationOpts: { numItems: 25, cursor: null } },
          (page) => page.page.length > 0,
        ),
      ),
      at(device.until<unknown[]>(gated, { run, lo: 1, hi: 2 }, (rows) => rows.length === 1)),
      at(device.until<unknown[]>(windowed, { run, lo: 2, hi: 3 }, (rows) => rows.length === 1)),
    ];
    const each = await bounded("note open", Promise.all(answered));
    const ms = Math.round(performance.now() - started);
    const asked = wire.asked(before);
    const reads = Object.entries(asked)
      .filter(([kind]) => kind.startsWith("read "))
      .reduce((sum, [, count]) => sum + count, 0);
    const holds = asked.hold ?? 0;
    return {
      queries: answered.length,
      reads,
      holds,
      "round trips": reads + holds,
      ms,
      "answered ms": each ?? [],
      asked,
    };
  }
}

/** The frames the device sent and received, counted by what the page protocol asked. */
class Wire {
  /** Each `embedded:pull` open on the wire, by query id: the pages it opens, in order. */
  private readonly reads = new Map<number, string[]>();
  private readonly pages = new Map<
    string,
    { opens: number; carried: number; pinned: number; bytes: number }
  >();
  private readonly mutations = new Map<number, string>();
  /** When each `ack` went and when the last answer came, for the round trip and the device's gap. */
  private readonly acked = new Map<number, number>();
  private answeredAt: number | undefined;
  private readonly counts = new Map<string, number>();
  private readonly requests = new Map<string, number>();
  /** Every page request sent, in order, with the functions a read opens. */
  private readonly log: { kind: string; opens: string[] }[] = [];
  private readonly waiting: (() => void)[] = [];
  /** The first frames since the last reset, each cut short, for reading a run by hand. */
  private readonly sequence: string[] = [];
  /** Each feed subscribed on the connection, by query id: its request, as sent. */
  private readonly feeds = new Map<number, string>();
  /** The feeds the device held when it last closed, by request. */
  private held = new Set<string>();
  private readonly watched = new Set<string>();
  /** Each query on the connection, by query id: its function and request kind. */
  private readonly kinds = new Map<number, string>();

  /**
   * The page requests sent, by kind (a read's by its function): each one the lane's round trip.
   * Given an earlier count, those sent since.
   */
  asked(since: Record<string, number> = {}): Record<string, number> {
    const asked: Record<string, number> = {};
    for (const [kind, count] of this.requests) {
      const sent = count - (since[kind] ?? 0);
      if (sent > 0) asked[kind] = sent;
    }
    return asked;
  }

  private count(kind: string): void {
    this.requests.set(kind, (this.requests.get(kind) ?? 0) + 1);
  }

  private ask(kind: string, opens: string[] = []): void {
    this.count(kind);
    this.log.push({ kind, opens });
    for (const sent of this.waiting.splice(0)) sent();
  }

  /** Resolves once the next page request is sent. */
  next(): Promise<void> {
    return new Promise((resolve) => this.waiting.push(resolve));
  }

  /** How many page requests have been sent. */
  sequenced(): number {
    return this.log.length;
  }

  /** The page requests sent since `from` before the first read that opens `functionName`. */
  ahead(from: number, functionName: string): number {
    const at = this.log.findIndex(
      (asked, index) =>
        index >= from && asked.opens.some((open) => open.replace(/\.js:/, ":") === functionName),
    );
    return (at === -1 ? this.log.length : at) - from;
  }

  /** The device closed: the feeds it held are what its reopen may ask again. */
  closed(): void {
    this.held = new Set(this.feeds.values());
  }

  reset(): void {
    this.sequence.length = 0;
    this.watched.clear();
    this.reads.clear();
    this.pages.clear();
    this.mutations.clear();
    this.counts.clear();
    this.acked.clear();
    this.answeredAt = undefined;
  }

  noted(label: string): number {
    return this.counts.get(label) ?? 0;
  }

  note(label: string, value: number): void {
    this.counts.set(label, (this.counts.get(label) ?? 0) + value);
  }

  opens(): Record<string, { opens: number; carried: number; pinned: number; bytes: number }> {
    return Object.fromEntries(this.pages);
  }

  report(): Json {
    return {
      counts: Object.fromEntries(this.counts),
      pages: this.opens(),
      sequence: [...this.sequence],
    };
  }

  private trace(text: string): void {
    if (this.sequence.length < 400) this.sequence.push(text.slice(0, 700));
  }

  sent(text: string): void {
    this.trace(`> ${text}`);
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    this.note(`sent ${String(frame.type)}`, 1);
    this.note("sent bytes", text.length);
    if (frame.type === "Connect") {
      this.reads.clear();
      this.feeds.clear();
    }
    if (frame.type === "Mutation" && typeof frame.requestId === "number") {
      const kind = Wire.kind(frame.args);
      if (frame.udfPath === "embedded:page") this.ask(kind);
      if (frame.udfPath === "embedded:push" && (kind === "open" || kind === "close"))
        this.count(`snapshot ${kind}`);
      this.mutations.set(frame.requestId, kind);
      if (kind === "ack") {
        const now = performance.now();
        this.acked.set(frame.requestId, now);
        if (this.answeredAt !== undefined) this.note("ack gap ms", now - this.answeredAt);
      }
      this.note(`sent ${String(frame.udfPath)} ${kind}`, 1);
    }
    if (frame.type !== "ModifyQuerySet" || !Array.isArray(frame.modifications)) return;
    for (const change of frame.modifications) {
      if (record(change) && change.type === "Remove" && typeof change.queryId === "number")
        this.feeds.delete(change.queryId);
      if (!record(change) || change.type !== "Add" || typeof change.queryId !== "number") continue;
      const kind = Wire.kind(change.args);
      this.kinds.set(change.queryId, `${String(change.udfPath)} ${kind}`.trim());
      if (change.udfPath === "embedded:pull" && kind === "feed") {
        const request = Wire.request(change.args);
        const fields = record(request) && Array.isArray(request.fields) ? request.fields.length : 0;
        const asked = JSON.stringify(request);
        this.feeds.set(change.queryId, asked);
        this.note("feed fields", fields);
        if (!this.held.has(asked)) this.note("feed fields asked anew", fields);
      }
      this.note(`add ${String(change.udfPath)} ${kind}`.trim(), 1);
      if (kind === "watch") {
        const asked = JSON.stringify(Wire.request(change.args));
        if (!this.watched.has(asked)) this.note("distinct watches", 1);
        this.watched.add(asked);
      }
      if (change.udfPath === "embedded:pull" && kind === "rerun") this.ask(`read ${kind}`);
      if (change.udfPath === "embedded:pull" && (kind === "snapshot" || kind === "feed"))
        this.count(kind === "feed" ? "feed" : "snapshot read");
      if (change.udfPath !== "embedded:pull" || kind !== "open") continue;
      const request = Wire.request(change.args);
      const opens = record(request) && Array.isArray(request.opens) ? request.opens : [];
      this.note("opens", opens.length);
      const named: string[] = [];
      for (const open of opens) {
        if (!record(open)) continue;
        const args = record(open.args) ? open.args : {};
        const options = record(args.paginationOpts) ? args.paginationOpts : {};
        const boundary = record(open.boundary) ? open.boundary.rowId : undefined;
        const page = `${String(open.functionName)} ${
          typeof options.cursor === "string"
            ? options.cursor.slice(-16)
            : typeof boundary === "string"
              ? `after ${boundary.slice(-8)}`
              : "first"
        }`;
        named.push(page);
        const held = this.pages.get(page) ?? { opens: 0, carried: 0, pinned: 0, bytes: 0 };
        held.opens += 1;
        if (open.end !== undefined) held.pinned += 1;
        const { predicted } = open;
        if (record(predicted)) {
          const fields = (name: string) => {
            const named = predicted[name];
            return Array.isArray(named) ? named.length : 0;
          };
          this.note("opens predicted", 1);
          this.note("predicted fields", fields("built") + fields("returned") + fields("outlined"));
        }
        this.pages.set(page, held);
      }
      this.ask(
        "read open",
        opens.flatMap((open) =>
          record(open) && typeof open.functionName === "string" ? [open.functionName] : [],
        ),
      );
      this.reads.set(change.queryId, named);
    }
  }

  received(text: string): void {
    this.trace(`< ${text}`);
    const frame: unknown = JSON.parse(text);
    if (!record(frame)) return;
    this.note(`received ${String(frame.type)}`, 1);
    this.note("received bytes", text.length);
    if (frame.type === "MutationResponse" && typeof frame.requestId === "number") {
      this.note(`answered ${this.mutations.get(frame.requestId) ?? "?"}`, 1);
      const sent = this.acked.get(frame.requestId);
      if (sent !== undefined) {
        this.answeredAt = performance.now();
        this.note("ack round trip ms", this.answeredAt - sent);
      }
    }
    if (frame.type !== "Transition" || !Array.isArray(frame.modifications)) return;
    const updated = new Set<string>();
    for (const change of frame.modifications)
      if (record(change) && typeof change.queryId === "number")
        updated.add(this.kinds.get(change.queryId) ?? "?");
    this.note(`received Transition ${[...updated].sort().join(", ") || "nothing"}`, 1);
    for (const change of frame.modifications) {
      if (!record(change) || typeof change.queryId !== "number") continue;
      const value = record(change.value) ? change.value : {};
      for (const page of Array.isArray(value.pages) ? value.pages : [value])
        if (record(page) && Array.isArray(page.changes))
          this.note("row bodies", page.changes.length);
      const read = this.reads.get(change.queryId);
      if (read === undefined || change.type !== "QueryUpdated") continue;
      // The registration names one group an open, in the order the open named them.
      const registration = record(change.value) ? change.value.registration : undefined;
      const groups =
        record(registration) && Array.isArray(registration.groups) ? registration.groups : [];
      const answered =
        record(change.value) && Array.isArray(change.value.pages) ? change.value.pages : [];
      let at = 0;
      for (const [index, group] of groups.entries()) {
        const count = record(group) && Array.isArray(group.pages) ? group.pages.length : 1;
        const pages = answered.slice(at, at + count);
        at += count;
        const held = this.pages.get(read[index] ?? "");
        if (held === undefined) continue;
        held.bytes += JSON.stringify(pages).length;
        if (record(group) && Array.isArray(group.pages)) held.carried += 1;
      }
    }
  }

  private static request(args: unknown): unknown {
    const first: unknown = Array.isArray(args) ? args[0] : undefined;
    return record(first) && record(first.request) ? first.request : first;
  }

  private static kind(args: unknown): string {
    const request = Wire.request(args);
    return record(request) && typeof request.kind === "string" ? request.kind : "";
  }
}
