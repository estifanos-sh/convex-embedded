import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Page } from "playwright";

import { Gate } from "./gate";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { EXPECTED, type Demo } from "./session";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";

/** Keys as Playwright names them, typed into the demo's editor; one character is typed as text. */
interface Case {
  readonly name: string;
  readonly keys: readonly string[];
  /** Keys typed once the case's keys settled, into wherever they left the caret. */
  readonly after?: readonly string[];
  /** The page reloads once settled and must show the same blocks. */
  readonly reload?: boolean;
  /** The blocks' texts at rest; a drawn case wants what its slow run shows. */
  readonly want?: readonly string[];
}

/** One run of a case: how its keys were typed, what the blocks showed, and how long it took. */
interface Run {
  readonly pace: "fast" | "slow";
  readonly got: readonly string[];
  readonly ms: number;
}

const LIST = makeFunctionReference<
  "query",
  { paginationOpts: { cursor: string | null; numItems: number } },
  { page: { _id: string }[] }
>("documents:list");
const DELETE = makeFunctionReference<"mutation", { id: string }, null>("documents:del");

/**
 * Clicks on a new document's "Start writing" before its first block shows: the demo loses a
 * click made as the document opens, which this check does not test, and the page settles after
 * each before the next.
 */
const STARTS = 3;
/** Rounds of each case, fast and slow alike. */
const ROUNDS = 5;
/** Drawn cases: each a sequence of `DRAWN_KEYS` keys from `ALPHABET`. */
const DRAWN = 5;
const DRAWN_KEYS = 12;
const ALPHABET = ["x", "y", "z", "Enter", "Tab", "Shift+Tab", "Backspace", "ArrowUp", "Home"];
const MANY = Array.from({ length: 70 }, () => ["a", "Enter"]).flat();

const CASES: readonly Case[] = [
  { name: "indent", keys: ["a", "Enter", "b", "Tab", "c"], want: ["a", "bc"] },
  {
    name: "outdent",
    keys: ["a", "Enter", "b", "Tab", "c", "Enter", "d", "Shift+Tab", "e"],
    want: ["a", "bc", "de"],
  },
  {
    name: "split",
    keys: ["a", "b", "c", "ArrowLeft", "Enter", "x", "y", "z"],
    after: ["Q"],
    want: ["ab", "xyzQc"],
  },
  {
    name: "split-text",
    keys: ["a", "b", "c", "ArrowLeft", "Enter", "x", "y", "z"],
    want: ["ab", "xyzc"],
  },
  {
    name: "split-end",
    keys: ["a", "Enter", "b", "c", "d", "e", "f", "g"],
    after: ["Q"],
    want: ["a", "bcdefgQ"],
  },
  {
    name: "splits",
    keys: ["a", "Enter", "a", "Enter", "a", "Enter", "a"],
    reload: true,
    want: ["a", "a", "a", "a"],
  },
  {
    name: "splits-pairs",
    keys: ["a", "b", "Enter", "a", "b", "Enter", "a", "b", "Enter", "a", "b", "Enter", "c"],
    reload: true,
    want: ["ab", "ab", "ab", "ab", "c"],
  },
  {
    name: "splits-many",
    keys: [...MANY, "z", "Enter", "y", "Enter", "w"],
    reload: true,
    want: [...Array.from({ length: 70 }, () => "a"), "z", "y", "w"],
  },
  {
    name: "arrows-up",
    keys: ["a", "b", "Enter", "c", "d", "ArrowUp", "x", "Home", "y"],
    want: ["yabx", "cd"],
  },
  {
    name: "arrows-left",
    keys: ["a", "b", "c", "Enter", "d", "ArrowLeft", "ArrowLeft", "e"],
    want: ["abce", "d"],
  },
  {
    name: "arrows-lines",
    keys: [
      "a",
      "Enter",
      "b",
      "Enter",
      "c",
      "ArrowUp",
      "ArrowUp",
      "End",
      "1",
      "ArrowDown",
      "Home",
      "2",
    ],
    want: ["a1", "2b", "c"],
  },
  {
    name: "arrows-held",
    keys: ["a", "Enter", "a", "Enter", "ArrowUp", "1", "ArrowUp", "Home", "2"],
    reload: true,
    want: ["2a", "a1", ""],
  },
];

/**
 * The `editor` product check (browsers): the notes demo's block editor (`demos/notes/web`), its
 * production build on the demo's own functions (`run.ts`), typed into as a person types: keys that
 * split, indent, outdent and move the caret, pressed with no pause between them (`fast`) and each
 * once the page settled from the one before (`slow`). A key pressed while a split or an indent is
 * in flight is held and plays where that intent leaves the caret, so both paces must leave the
 * blocks the same, each case's wanted texts, and a drawn case's fast run what its slow run shows;
 * a case that reloads must show them again after the reload. Each case runs `ROUNDS` times at each
 * pace, each run a new document on a fresh profile and user of its own. The page settles on events: its sync badge reads
 * `Synced` (no keystroke, intent or mutation in flight) and every block shows its hosted id, the
 * device online and idle. Nothing may be thrown or logged as an error on the page. Each run's
 * milliseconds are reported, never bounded; each wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS`
 * as a hang guard. It writes `PREFIX.backend.SCALE.editor.json` and exits 1 when red.
 */
export class EditorCheck {
  private readonly tag = crypto.randomUUID().replaceAll("-", "").slice(0, 8);
  private readonly gate: Gate;
  private readonly hosted: ConvexHttpClient;
  private seed = 1;

  constructor(
    private readonly setting: Setting,
    private readonly browser: string,
    private readonly demo: Demo,
  ) {
    this.gate = new Gate(new URL(demo.url), "hang");
    this.hosted = new ConvexHttpClient(demo.url);
  }

  async run(): Promise<void> {
    const { scale, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "editor", this.browser);
    verdict.watch();
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the editor check stalled past its guard at ${stage}`),
      guardMs,
    );
    const started = performance.now();
    await this.gate.open(this.demo.port);
    this.gate.raise();
    const failures: string[] = [];
    const reports: { name: string; keys: readonly string[]; wrong: number; runs: Run[] }[] = [];
    const cases = [...CASES, ...this.drawn()];
    for (const each of cases) {
      stage = each.name;
      const runs: Run[] = [];
      let wrong = 0;
      for (let round = 0; round < ROUNDS; round += 1) {
        const slow = await this.typed(each, "slow", round, failures);
        const fast = await this.typed(each, "fast", round, failures);
        if (slow === undefined || fast === undefined) continue;
        runs.push(slow, fast);
        const want =
          each.want === undefined
            ? slow.got
            : each.reload === true
              ? [...each.want, "reloaded", ...each.want]
              : each.want;
        for (const run of each.want === undefined ? [fast] : [slow, fast]) {
          if (JSON.stringify(run.got) === JSON.stringify(want)) continue;
          wrong += 1;
          failures.push(
            `${each.name} ${run.pace}: ${JSON.stringify(run.got)}, wanted ${JSON.stringify(want)}`,
          );
        }
      }
      reports.push({ name: each.name, keys: each.keys, wrong, runs });
      const ms = runs.map((run) => Math.round(run.ms));
      console.log(
        `editor ${this.browser} ${each.name}: wrong ${wrong}/${each.want === undefined ? ROUNDS : 2 * ROUNDS}, ${runs.length} runs, ms ${ms.join(" ")}`,
      );
    }
    clearTimeout(guard);
    this.gate.close();
    const unique = [...new Set(failures)];
    for (const failure of unique) console.error(`editor ${this.browser}: ${failure}`);
    const row: Row = {
      browser: this.browser,
      scale,
      subject: "embedded",
      workload: "editor",
      phase: "once",
      ops: reports.reduce((sum, report) => sum + report.runs.length, 0),
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.editor.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(
        path,
        JSON.stringify(
          {
            browser: this.browser,
            rows: [row],
            scale,
            cases: reports,
            check: { pass: unique.length === 0, failures: unique },
          },
          null,
          2,
        ),
      );
    }
    process.exit(unique.length === 0 ? 0 : 1);
  }

  /** The drawn cases, the same sequences every run. */
  private drawn(): Case[] {
    const next = (): number => {
      this.seed = (this.seed * 1664525 + 1013904223) >>> 0;
      return this.seed / 2 ** 32;
    };
    return Array.from({ length: DRAWN }, (_, at) => ({
      name: `drawn-${at}`,
      keys: Array.from(
        { length: DRAWN_KEYS },
        () => ALPHABET[Math.floor(next() * ALPHABET.length)] ?? "x",
      ),
    }));
  }

  private async signIn(page: Page, user: string): Promise<void> {
    const { settleMs } = this.setting;
    const name = page.getByLabel("Your name");
    await name.fill(user, { timeout: settleMs });
    await name.press("Enter");
    await page.locator('[data-auth="accepted"]').waitFor({ timeout: settleMs });
  }

  /**
   * {@link EditorCheck.type} on a device of its own, a fresh profile signed in as a user of its
   * own; a failure, or anything the page threw, is recorded naming the case, pace and round, the
   * page's screenshot beside the report. The deployment's documents are deleted after it, so each
   * run's document is the only one: the demo leaves the editor of a new document loading once the
   * deployment holds 32, which this check does not test.
   */
  private async typed(
    each: Case,
    pace: Run["pace"],
    round: number,
    failures: string[],
  ): Promise<Run | undefined> {
    const { out, stores } = this.setting;
    const name = `editor-${this.tag}-${each.name}-${pace}-${round}`;
    const device = new BrowserReplica(
      this.browser,
      join(stores, name),
      this.demo.built,
      `http://127.0.0.1:${this.demo.port}`,
      1,
      "",
      true,
    );
    let run: Run | undefined;
    try {
      await device.open(true);
      await this.signIn(device.page, name);
      run = await this.type(device, each, pace);
    } catch (error) {
      if (out !== undefined)
        await device.page
          .screenshot({ path: `${out}.editor.${each.name}.${pace}.png` })
          .catch(() => undefined);
      failures.push(`${each.name} ${pace} round ${round}: ${Verdict.message(error)}`);
    }
    const thrown = device.thrown.filter((line) => !EXPECTED.test(line));
    if (thrown.length > 0)
      failures.push(
        `${each.name} ${pace} round ${round}: the page threw or logged: ${thrown.join(" | ")}`,
      );
    await device.destroy();
    await this.empty();
    return run;
  }

  /** Deletes every document the deployment holds, through its own `documents:del`. */
  private async empty(): Promise<void> {
    for (;;) {
      const listed = await this.hosted.query(LIST, {
        paginationOpts: { cursor: null, numItems: 64 },
      });
      if (listed.page.length === 0) return;
      for (const document of listed.page) await this.hosted.mutation(DELETE, { id: document._id });
    }
  }

  /** Types `each` into a new document at `pace`, and reads its blocks once the page settled. */
  private async type(device: BrowserReplica, each: Case, pace: Run["pace"]): Promise<Run> {
    const { page } = device;
    const { settleMs } = this.setting;
    await page.getByLabel("Create document").click({ timeout: settleMs });
    const input = page.locator("[data-block] [contenteditable]").first();
    for (let click = 0; (await input.count()) === 0; click += 1) {
      if (click === STARTS) throw new Error(`no block after ${STARTS} clicks on "Start writing"`);
      await page.getByText("Start writing").click({ timeout: settleMs });
      await this.settled(device);
    }
    await input.click({ timeout: settleMs });
    const from = performance.now();
    for (const key of each.keys) {
      await press(page, key);
      if (pace === "slow") await this.settled(device);
    }
    await this.settled(device);
    for (const key of each.after ?? []) {
      await press(page, key);
      if (pace === "slow") await this.settled(device);
    }
    await this.settled(device);
    const ms = performance.now() - from;
    const got = await texts(page);
    if (each.reload === true) {
      await page.reload();
      await page.locator("[data-block]").first().waitFor({ timeout: settleMs });
      await this.settled(device);
      got.push("reloaded", ...(await texts(page)));
    }
    return { pace, got, ms };
  }

  /**
   * Resolves once the page settled: the device online and idle, its sync badge reading `Synced`,
   * and every block shown under its hosted id, each heard as the page's DOM or connection changes.
   */
  private async settled(device: BrowserReplica): Promise<void> {
    const { settleMs } = this.setting;
    await device.idle();
    await device.page.evaluate(
      (bound) =>
        new Promise<void>((resolve, reject) => {
          const client = globalThis.__convexEmbeddedDemoClient;
          const observer = new MutationObserver(() => check());
          let stop = (): void => undefined;
          const timer = setTimeout(() => {
            observer.disconnect();
            stop();
            reject(new Error("the editor did not settle"));
          }, bound);
          const check = (): void => {
            const badge = document.querySelector(".syncStatus")?.getAttribute("aria-label");
            if (badge !== "Synced" || document.querySelector('[data-block*="|"]') !== null) return;
            clearTimeout(timer);
            observer.disconnect();
            stop();
            resolve();
          };
          observer.observe(document.body, {
            subtree: true,
            childList: true,
            attributes: true,
            characterData: true,
          });
          if (client !== undefined) stop = client.subscribeToConnectionState(() => check());
          check();
        }),
      settleMs,
    );
  }
}

async function press(page: Page, key: string): Promise<void> {
  if (key.length > 1) await page.keyboard.press(key);
  else await page.keyboard.type(key);
}

/** The texts of the open document's blocks, in the order the editor shows them. */
function texts(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    [...document.querySelectorAll("[data-block]")].map(
      (block) => block.querySelector("[contenteditable]")?.textContent ?? "",
    ),
  );
}
