import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference, type FunctionReference } from "convex/server";
import type { Value } from "convex/values";
import type { Page } from "playwright";

import { Gate } from "./gate";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { EXPECTED, type Demo } from "./session";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";

declare global {
  var __editorHold:
    | {
        query: string | undefined;
        owed: Set<() => void>;
        pages: Map<Answers, number>;
        writes: Writes;
        refiled(bound: number): Promise<void>;
      }
    | undefined;
}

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

interface Answers {
  localQueryResult(): unknown;
  onUpdate(listener: () => void): () => void;
}

/** The writes a pace holds the answers of: the mutations it names, whether their answers wait, and those that wait. */
interface Writes {
  held: boolean;
  names: readonly string[];
  due: (() => void)[];
  ran: Promise<void>;
  answered: () => void;
}

/** One run of a case: how its keys were typed, what the blocks showed, and how long it took. */
interface Run {
  readonly pace: "fast" | "slow" | "awaiting" | "unwritten" | (typeof HOLDS)[number];
  readonly got: readonly string[];
  readonly ms: number;
}

/**
 * A walk through the demo's documents on the device, each the shape of a bug the demo had:
 * `reopen` opens a document with text, an empty one, the first again and the empty one again;
 * `crowd` makes two documents once the deployment holds more than a page of the list; `delete`
 * makes a document, deletes it through the page once it settled, and makes another.
 */
interface Flow {
  readonly name: "reopen" | "crowd" | "delete";
  /** What the walk read: each document it opened, as `title:texts` or its blocks' texts. */
  readonly want: readonly string[];
}

const LIST = makeFunctionReference<
  "query",
  { paginationOpts: { cursor: string | null; numItems: number } },
  { page: { _id: string }[] }
>("documents:list");
const WRITE = makeFunctionReference<"mutation", Record<string, never>, { _id: string }>(
  "documents:write",
);

/** The documents a crowded deployment holds before `crowd` makes its own: more than the list's 32-row page. */
const CROWD = 40;
/** A hang guard: the milliseconds a reloaded page may show no block before it counts as held open. */
const HOLD_GUARD = 4000;
/** Rounds of each case, fast and slow alike. */
const ROUNDS = 5;
/** Drawn cases: each a sequence of `DRAWN_KEYS` keys from `ALPHABET`. */
const DRAWN = 5;
const DRAWN_KEYS = 12;
const ALPHABET = ["x", "y", "z", "Enter", "Tab", "Shift+Tab", "Backspace", "ArrowUp", "Home"];
const INTENTS = new Set(["Enter", "Tab", "Shift+Tab", "Backspace"]);
const HOLDS = ["held", "late", "refiled"] as const;
const AWAITED = ["blocks:split", "blocks:merge"];
const MANY = Array.from({ length: 70 }, () => ["a", "Enter"]).flat();

const FLOWS: readonly Flow[] = [
  { name: "reopen", want: ["A:a", "B:", "A:a", "B:"] },
  { name: "crowd", want: ["a", "b"] },
  { name: "delete", want: ["a", "deleted", "b"] },
];

const CASES: readonly Case[] = [
  { name: "start", keys: ["a"], want: ["a"] },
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
  { name: "split-click", keys: ["a", "b", "Enter", "Click:0", "End", "x"], want: ["abx", ""] },
  {
    name: "split-click-keys",
    keys: ["a", "b", "Enter", "c", "d", "Click:0", "End", "x"],
    want: ["abx", "cd"],
  },
  {
    name: "split-click-pair",
    keys: ["a", "😀", "ArrowLeft", "Enter", "Click:0", "Home", "ArrowRight", "😁"],
    want: ["a😁", "😀"],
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
 * a case that reloads must show them again after the reload. Before them each {@link Flow} walks
 * the device's documents, at both paces, and must read what it wants. Each case and flow runs
 * `ROUNDS` times at each pace on a fresh profile and user of its own, each run a new document
 * made by one click on the page's create button and one on its "Start writing", and the
 * deployment keeps every document, so the list grows past its first page. The page settles on
 * events: its sync badge reads `Synced` (no keystroke, intent or mutation in flight) and every
 * block shows its hosted id, the device online and idle. Nothing may be thrown or logged as an
 * error on the page. Each run's milliseconds are reported, never bounded; each wait is bounded by
 * `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes `PREFIX.backend.SCALE.editor.json` and
 * exits 1 when red.
 */
export class EditorCheck {
  private readonly tag = crypto.randomUUID().replaceAll("-", "").slice(0, 8);
  private readonly gate: Gate;
  private readonly hosted: ConvexHttpClient;
  private seed = 1;
  private reloads = 0;
  private held = 0;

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
    const cases: readonly (Case | Flow)[] = [...FLOWS, ...CASES, ...this.drawn()];
    for (const each of cases) {
      stage = each.name;
      const runs: Run[] = [];
      let wrong = 0;
      const device = await this.device(each.name, failures);
      for (let round = 0; round < ROUNDS && device !== undefined; round += 1) {
        stage = `${each.name} slow round ${round}`;
        const slow = await this.typed(device, each, "slow", round, failures);
        stage = `${each.name} fast round ${round}`;
        const fast = await this.typed(device, each, "fast", round, failures);
        const holds = round === 0 ? holdsOf(each) : [];
        const held: Run[] = [];
        for (const pace of holds) {
          stage = `${each.name} ${pace} round ${round}`;
          const run = await this.typed(device, each, pace, round, failures);
          if (run !== undefined) held.push(run);
        }
        const ran = [slow, fast, ...held].filter((run) => run !== undefined);
        wrong += 2 + holds.length - ran.length;
        runs.push(...ran);
        if (slow === undefined || fast === undefined) continue;
        const want =
          each.want === undefined
            ? slow.got
            : "reload" in each && each.reload === true
              ? [...each.want, "reloaded", ...each.want]
              : each.want;
        for (const run of each.want === undefined ? [fast, ...held] : [slow, fast, ...held]) {
          if (JSON.stringify(run.got) === JSON.stringify(want)) continue;
          wrong += 1;
          failures.push(
            `${each.name} ${run.pace}: ${JSON.stringify(run.got)}, wanted ${JSON.stringify(want)}`,
          );
        }
      }
      await device?.destroy();
      const keys = "keys" in each ? each.keys : [];
      reports.push({ name: each.name, keys, wrong, runs });
      const ms = runs.map((run) => Math.round(run.ms));
      console.log(
        `editor ${this.browser} ${each.name}: wrong ${wrong}/${(each.want === undefined ? ROUNDS : 2 * ROUNDS) + holdsOf(each).length}, ${runs.length} runs, ms ${ms.join(" ")}`,
      );
    }
    clearTimeout(guard);
    console.log(`editor ${this.browser}: held open ${this.held} of ${this.reloads} reloads`);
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

  /** A device on a fresh profile, signed in as a user of its own; `undefined`, recorded, when it fails. */
  private async device(name: string, failures: string[]): Promise<BrowserReplica | undefined> {
    const { stores, settleMs } = this.setting;
    const user = `editor-${this.tag}-${name}`;
    const device = new BrowserReplica(
      this.browser,
      join(stores, user),
      this.demo.built,
      `http://127.0.0.1:${this.demo.port}`,
      1,
      "",
      true,
    );
    try {
      await EditorCheck.bounded(device.open(true), settleMs, () => "its client did not open");
      const field = device.page.getByLabel("Your name");
      await field.fill(user, { timeout: settleMs });
      await field.press("Enter");
      await device.page.locator('[data-auth="accepted"]').waitFor({ timeout: settleMs });
      return device;
    } catch (error) {
      failures.push(`${name}: the device did not open: ${Verdict.message(error)}`);
      await device.destroy();
      return undefined;
    }
  }

  /**
   * {@link EditorCheck.type} or {@link EditorCheck.walk} on `device`; a failure, or anything the
   * page threw meanwhile, is recorded naming the case, pace and round, the page's screenshot
   * beside the report, and the page loads again for the next run.
   */
  private async typed(
    device: BrowserReplica,
    each: Case | Flow,
    pace: Run["pace"],
    round: number,
    failures: string[],
  ): Promise<Run | undefined> {
    const { out, settleMs } = this.setting;
    const before = device.thrown.length;
    let run: Run | undefined;
    try {
      run =
        "keys" in each ? await this.type(device, each, pace) : await this.walk(device, each, pace);
    } catch (error) {
      if (out !== undefined)
        await device.page
          .screenshot({ path: `${out}.editor.${each.name}.${pace}.png` })
          .catch(() => undefined);
      failures.push(`${each.name} ${pace} round ${round}: ${Verdict.message(error)}`);
      await device.page.reload().catch(() => undefined);
      await device.page
        .getByLabel("Create document")
        .waitFor({ timeout: settleMs })
        .catch(() => undefined);
    }
    const thrown = device.thrown.slice(before).filter((line) => !EXPECTED.test(line));
    if (thrown.length > 0)
      failures.push(
        `${each.name} ${pace} round ${round}: the page threw or logged: ${thrown.join(" | ")}`,
      );
    return run;
  }

  /**
   * Makes a new document with one click on the page's create button, and its first block with one
   * click on its "Start writing", and puts the caret in that block.
   */
  private async create(page: Page): Promise<void> {
    const { settleMs } = this.setting;
    const blocks = page.locator("[data-block] [contenteditable]");
    await page.getByLabel("Create document").click({ timeout: settleMs });
    await page.getByText("Start writing").click({ timeout: settleMs });
    await blocks.first().waitFor({ timeout: settleMs });
    await blocks.first().click({ timeout: settleMs });
  }

  /** Types `each` into a new document at `pace`, and reads its blocks once the page settled. */
  private async type(device: BrowserReplica, each: Case, pace: Run["pace"]): Promise<Run> {
    const { page } = device;
    const holds =
      pace === "held"
        ? "documents:blocks"
        : pace === "slow" || pace === "fast" || pace === "awaiting" || pace === "unwritten"
          ? undefined
          : "documents:block";
    if (holds !== undefined) await this.hold(page, undefined);
    await this.create(page);
    const from = performance.now();
    const first = each.keys.findIndex((key) => INTENTS.has(key));
    const written = first >= 0 && each.keys.slice(first).some(character);
    let holding = false;
    try {
      if (pace === "unwritten") {
        await this.hold(page, undefined, ["blocks:type"]);
        holding = true;
      }
      for (const key of each.keys) {
        if (holds !== undefined && !holding && INTENTS.has(key)) {
          await this.settled(device);
          if (pace === "refiled") this.gate.pause();
          await this.hold(page, holds, pace === "refiled" ? ["blocks:type"] : []);
          holding = true;
        }
        if (pace === "awaiting" && !holding && INTENTS.has(key)) {
          await this.settled(device);
          await this.hold(page, undefined, AWAITED);
          holding = true;
        }
        await press(page, key);
        if (pace === "awaiting" && holding && key.startsWith("Click:")) await this.answered(page);
        if (pace === "slow") await this.settled(device);
      }
      if (pace === "unwritten") await this.answered(page);
      if (holding && pace === "refiled") {
        if (written) await this.ran(page);
        this.gate.resume();
        await this.refiled(page);
      }
    } finally {
      this.gate.resume();
    }
    if (holding) {
      await this.settled(device, pace !== "held");
      await this.hold(page, undefined);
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
      await this.reload(page);
      await this.settled(device);
      got.push("reloaded", ...(await texts(page)));
    }
    return { pace, got, ms };
  }

  /** A page showing no block within `HOLD_GUARD` is held open (docs/spec/storage/opfs.md, Again): it is woken by a key press and counted. */
  private async reload(page: Page): Promise<void> {
    const { settleMs } = this.setting;
    const first = page.locator("[data-block]").first();
    await page.reload();
    this.reloads += 1;
    const shown = await first.waitFor({ timeout: HOLD_GUARD }).then(
      () => true,
      () => false,
    );
    if (shown) return;
    this.held += 1;
    await page.keyboard.press("Shift");
    await first.waitFor({ timeout: settleMs });
  }

  /** `wait`, or a failure saying `what` once `bound` milliseconds pass: a hang guard. */
  private static async bounded<T>(wait: Promise<T>, bound: number, what: () => string): Promise<T> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      return await Promise.race([
        wait,
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => reject(new Error(what())), bound);
        }),
      ]);
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * Holds the page's answers of `query` (the `held`, `late` and `refiled` paces, `SPEC.md`), with
   * `writes` the answers of its keystroke writes too, or releases them (`undefined`), each listener
   * a held watch owes and still listens with called once.
   */
  private async hold(
    page: Page,
    query: string | undefined,
    writes: readonly string[] = [],
  ): Promise<void> {
    await page.evaluate(
      async ({ holding, bound, owing }) => {
        const client = globalThis.__convexEmbeddedDemoClient;
        if (client === undefined) throw new Error("the demo published no client");
        let hold = globalThis.__editorHold;
        if (hold === undefined) {
          const pages = new Map<Answers, number>();
          const minted = (): string[] =>
            [...pages.keys()].flatMap((watch) => {
              const result = watch.localQueryResult();
              if (typeof result !== "object" || result === null || !("page" in result)) return [];
              const rows: unknown = result.page;
              if (!Array.isArray(rows)) return [];
              return rows.flatMap((row: unknown) =>
                typeof row === "object" &&
                row !== null &&
                "_id" in row &&
                typeof row._id === "string" &&
                row._id.includes("|")
                  ? [row._id]
                  : [],
              );
            });
          const held: NonNullable<typeof globalThis.__editorHold> = {
            query: undefined,
            owed: new Set<() => void>(),
            pages,
            writes: {
              held: false,
              names: [],
              due: [],
              ran: Promise.resolve(),
              answered: () => undefined,
            },
            refiled: (within: number) =>
              new Promise<void>((resolve, reject) => {
                const stops: (() => void)[] = [];
                const timer = setTimeout(() => {
                  for (const stop of stops) stop();
                  reject(new Error(`the pages kept minted ids: ${minted().join(", ")}`));
                }, within);
                const check = (): void => {
                  if (minted().length > 0) return;
                  clearTimeout(timer);
                  for (const stop of stops) stop();
                  resolve();
                };
                for (const watch of pages.keys()) stops.push(watch.onUpdate(check));
                check();
              }),
          };
          hold = held;
          globalThis.__editorHold = held;
          const watchQuery = client.watchQuery.bind(client);
          const mutation = client.mutation.bind(client);
          const named = Symbol.for("functionName");
          Object.defineProperty(client, "watchQuery", {
            value: (reference: FunctionReference<"query">, args: Record<string, Value>) => {
              const watch: Answers = watchQuery(reference, args);
              const name: unknown = Reflect.get(reference, named);
              if (typeof name !== "string") return watch;
              return {
                localQueryResult: () =>
                  held.query === name && name === "documents:block"
                    ? undefined
                    : watch.localQueryResult(),
                onUpdate: (listener: () => void) => {
                  const stop = watch.onUpdate(() => {
                    if (held.query === name) held.owed.add(listener);
                    else listener();
                  });
                  const counted = name === "documents:blocks";
                  if (counted) pages.set(watch, (pages.get(watch) ?? 0) + 1);
                  return () => {
                    stop();
                    held.owed.delete(listener);
                    if (!counted) return;
                    const left = (pages.get(watch) ?? 1) - 1;
                    if (left > 0) pages.set(watch, left);
                    else pages.delete(watch);
                  };
                },
              };
            },
          });
          Object.defineProperty(client, "mutation", {
            value: (reference: FunctionReference<"mutation">, args: Record<string, Value>) => {
              const run: Promise<unknown> = mutation(reference, args);
              const { writes: owed } = held;
              const name: unknown = Reflect.get(reference, named);
              if (!owed.held || typeof name !== "string" || !owed.names.includes(name)) return run;
              return new Promise((resolve, reject) => {
                const settle = (answer: () => void): void => {
                  owed.answered();
                  if (owed.held) owed.due.push(answer);
                  else answer();
                };
                run.then(
                  (value) => settle(() => resolve(value)),
                  (error: unknown) => settle(() => reject(error)),
                );
              });
            },
          });
        }
        if (holding !== undefined || owing.length > 0) {
          if (holding !== undefined) hold.query = holding;
          if (owing.length > 0) {
            let answered = (): void => undefined;
            const ran = new Promise<void>((resolve) => {
              answered = resolve;
            });
            hold.writes = { held: true, names: owing, due: [], ran, answered };
          }
          return;
        }
        if (hold.query === "documents:block") {
          await hold.refiled(bound);
          for (let frame = 0; frame < 2; frame += 1)
            await new Promise((resolve) => requestAnimationFrame(resolve));
        }
        hold.query = undefined;
        hold.writes.held = false;
        for (const answer of hold.writes.due.splice(0)) answer();
        const owed = [...hold.owed];
        hold.owed.clear();
        for (const listener of owed) listener();
      },
      { holding: query, bound: this.setting.settleMs, owing: writes },
    );
  }

  /** Resolves once a keystroke write the `refiled` pace holds has run and answered its watches. */
  private async ran(page: Page): Promise<void> {
    await page.evaluate(async (bound) => {
      const writes = globalThis.__editorHold?.writes;
      if (writes === undefined) throw new Error("the page holds no writes");
      let timer: ReturnType<typeof setTimeout> | undefined;
      await Promise.race([
        writes.ran,
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => reject(new Error("no held keystroke write ran")), bound);
        }),
      ]);
      clearTimeout(timer);
    }, this.setting.settleMs);
  }

  /** Answers the writes the `awaiting` or `unwritten` pace held, once the keys it holds them past are pressed. */
  private async answered(page: Page): Promise<void> {
    await page.evaluate(() => {
      const writes = globalThis.__editorHold?.writes;
      if (writes === undefined) throw new Error("the page holds no writes");
      writes.held = false;
      for (const answer of writes.due.splice(0)) answer();
    });
  }

  /** The writes the `refiled` pace held answer, in order, once the pages hold only hosted ids. */
  private async refiled(page: Page): Promise<void> {
    await page.evaluate(async (bound) => {
      const hold = globalThis.__editorHold;
      if (hold === undefined) throw new Error("the page holds no writes");
      await hold.refiled(bound);
      hold.writes.held = false;
      for (const answer of hold.writes.due.splice(0)) answer();
    }, this.setting.settleMs);
  }

  /** Walks `flow` at `pace`, the page settling after each step when slow, and what it read. */
  private async walk(device: BrowserReplica, flow: Flow, pace: Run["pace"]): Promise<Run> {
    const { page } = device;
    const { settleMs } = this.setting;
    const step = async (): Promise<void> => {
      if (pace === "slow") await this.settled(device);
    };
    const from = performance.now();
    const got: string[] = [];
    if (flow.name === "reopen") {
      const titles = { A: `${this.tag} ${pace} A ${crypto.randomUUID()}`, B: "" };
      titles.B = titles.A.replace(" A ", " B ");
      await this.create(page);
      await press(page, "a");
      await page.getByLabel("Document title").fill(titles.A);
      await step();
      await page.getByLabel("Create document").click({ timeout: settleMs });
      await page.getByText("Start writing").waitFor({ timeout: settleMs });
      await page.getByLabel("Document title").fill(titles.B);
      await step();
      for (const name of ["A", "B", "A", "B"] as const) {
        await page
          .locator(`.documentRowSelect[title="${titles[name]}"]`)
          .click({ timeout: settleMs });
        await page.getByLabel("Write at the end").waitFor({ timeout: settleMs });
        await step();
        got.push(`${name}:${(await texts(page)).join(",")}`);
      }
    } else if (flow.name === "crowd") {
      const held = await this.hosted.query(LIST, {
        paginationOpts: { cursor: null, numItems: CROWD },
      });
      for (let at = held.page.length; at < CROWD; at += 1) await this.hosted.mutation(WRITE, {});
      for (const key of ["a", "b"]) {
        await this.create(page);
        await press(page, key);
        await step();
        await this.settled(device);
        got.push(...(await texts(page)));
      }
    } else {
      await this.create(page);
      await press(page, "a");
      await step();
      await this.settled(device);
      got.push(...(await texts(page)));
      await page.locator('button[aria-label="Delete document"]').click({ timeout: settleMs });
      await page.locator(".deleteDialog .dangerButton").click({ timeout: settleMs });
      await page.locator(".deleteDialog").waitFor({ state: "detached", timeout: settleMs });
      got.push("deleted");
      await step();
      await this.create(page);
      await press(page, "b");
      await this.settled(device);
      got.push(...(await texts(page)));
    }
    await this.settled(device);
    return { pace, got, ms: performance.now() - from };
  }

  /**
   * Resolves once the page settled: the device online and idle, its sync badge reading `Synced`, and
   * unless `minted` every block shown under its hosted id, heard as the page's DOM or connection changes.
   */
  private async settled(device: BrowserReplica, minted = false): Promise<void> {
    const { settleMs } = this.setting;
    await EditorCheck.bounded(device.idle(), settleMs, () => {
      const replication = device.state()?.replication;
      return `the device did not go idle: ${JSON.stringify(replication)}`;
    });
    await device.page.evaluate(
      ({ bound, shown }) =>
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
            if (badge !== "Synced") return;
            if (!shown && document.querySelector('[data-block*="|"]') !== null) return;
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
      { bound: settleMs, shown: minted },
    );
  }
}

function holdsOf(each: Case | Flow): readonly Run["pace"][] {
  if (!("keys" in each)) return [];
  return each.keys.some((key) => key.startsWith("Click:"))
    ? [...HOLDS, "awaiting", "unwritten"]
    : HOLDS;
}

async function press(page: Page, key: string): Promise<void> {
  if (key.startsWith("Click:"))
    await page
      .locator("[data-block] [contenteditable]")
      .nth(Number(key.slice("Click:".length)))
      .click();
  else if (character(key)) await page.keyboard.type(key);
  else await page.keyboard.press(key);
}

function character(key: string): boolean {
  return /^.$/su.test(key);
}

/** The texts of the open document's blocks, in the order the editor shows them. */
function texts(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    [...document.querySelectorAll("[data-block]")].map(
      (block) => block.querySelector("[contenteditable]")?.textContent ?? "",
    ),
  );
}
