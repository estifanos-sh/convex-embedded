import { execFile } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { promisify } from "node:util";

import { type Browser, type BrowserContext, chromium, type Page, webkit } from "playwright";

import { Backend } from "../../../../tools/backend.ts";
import type { Told } from "../tabs/page.ts";
import { record } from "./json.ts";
import { Origin } from "./origin.ts";

const run = promisify(execFile);

/**
 * The longest any one wait of the row may take before it fails: a hang guard for the harness,
 * never a product clock.
 */
const GUARD = 120_000;
/** The rounds each leg types, every typing tab one keystroke a round. */
const ROUNDS = 12;
/** The harness's pace between rounds: the typists' rate, not a product clock. */
const PACE = 30;

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

function decodeTold(told: unknown): Told | undefined {
  if (!record(told)) return undefined;
  const text = (field: unknown): string => (typeof field === "string" ? field : "");
  switch (told.kind) {
    case "opened":
      return { kind: "opened" };
    case "failed":
    case "refused":
      return { kind: told.kind, error: text(told.error) };
    case "state":
      return {
        kind: "state",
        inflight: typeof told.inflight === "number" ? told.inflight : 0,
        connected: told.connected === true,
      };
    case "answer":
      return { kind: "answer", text: typeof told.text === "string" ? told.text : null };
    case "unanswered":
      return { kind: "unanswered" };
    case "invoked":
    case "staged":
      return { kind: told.kind, text: text(told.text) };
    case "linked":
      return { kind: "linked", runner: text(told.runner) };
    case "reported":
      return { kind: "reported", report: text(told.report), on: told.on === true };
    default:
      return undefined;
  }
}

/** How a tab ended: closed by the row, or crashed. */
type Death = "closed" | "crashed";

/** The error a call meets when its tab ends by each death, the only errors a death explains. */
const SHUTDOWN: Record<Death, RegExp> = { closed: /has been closed/, crashed: /crash/i };

/** One tab of a device: its page, and the latest of each report it sent. */
class Tab {
  readonly name: string;
  readonly page: Page;
  opened: "opening" | "opened" | { readonly failed: string } = "opening";
  state = { inflight: 0, connected: false };
  /** The watch's last answer: `undefined` while it loads. */
  answer: string | null | undefined = undefined;
  /** Each refusal of the watch, and whether the tab was connected when it came. */
  readonly refusals: { error: string; connected: boolean }[] = [];
  died: Death | undefined = undefined;
  /** Each keystroke whose invocation the page's report of reached the row. */
  readonly invoked = new Set<string>();
  /** Each keystroke whose stage frame the page reported written. */
  readonly staged = new Set<string>();
  /** Each link the client opened and each `report` it asked over one, in order. */
  readonly asks: (
    | { readonly kind: "linked"; readonly runner: string }
    | { readonly kind: "reported"; readonly report: string; readonly on: boolean }
  )[] = [];
  /** The death the row is about to give the tab: the only one its calls' errors may be. */
  planned: Death | undefined = undefined;
  private readonly waiting = new Set<() => void>();

  private constructor(name: string, page: Page) {
    this.name = name;
    this.page = page;
  }

  /** A tab of `context` at `origin`, its client replicating with `deployment`. */
  static async open(
    name: string,
    context: BrowserContext,
    origin: Origin,
    deployment: string,
  ): Promise<Tab> {
    const tab = new Tab(name, await context.newPage());
    await tab.page.exposeBinding("typistTold", (_source, told: unknown) => tab.told(told));
    tab.page.on("close", () => tab.end("closed"));
    tab.page.on("crash", () => tab.end("crashed"));
    tab.page.on("console", (message) => {
      if (message.type() === "error") console.log(`browser ${name}: ${message.text()}`);
    });
    await tab.page.goto(`${origin.url}?open=${encodeURIComponent(deployment)}`);
    await tab.until("its open", () => tab.opened !== "opening");
    if (typeof tab.opened === "object") throw new Error(`browser ${name}: ${tab.opened.failed}`);
    return tab;
  }

  private told(message: unknown): void {
    const told = decodeTold(message);
    if (told === undefined) return;
    if (told.kind === "opened") this.opened = "opened";
    else if (told.kind === "failed") this.opened = { failed: told.error };
    else if (told.kind === "state") this.state = told;
    else if (told.kind === "answer") this.answer = told.text;
    else if (told.kind === "unanswered") this.answer = undefined;
    else if (told.kind === "invoked") this.invoked.add(told.text);
    else if (told.kind === "staged") this.staged.add(told.text);
    else if (told.kind === "linked" || told.kind === "reported") this.asks.push(told);
    else this.refusals.push({ error: told.error, connected: this.state.connected });
    this.wake();
  }

  private end(death: Death): void {
    this.died ??= death;
    this.wake();
  }

  /** Looks again at each wait of the tab: something it may wait on changed. */
  wake(): void {
    for (const look of this.waiting) look();
  }

  /** Resolves once `held` holds of the tab; the row fails if the tab dies first. */
  until(what: string, held: () => boolean): Promise<void> {
    return new Promise((resolve, reject) => {
      const guard = setTimeout(() => {
        this.waiting.delete(look);
        reject(new Error(`browser ${this.name} never reached ${what}`));
      }, GUARD);
      const look = (): void => {
        if (held()) {
          clearTimeout(guard);
          this.waiting.delete(look);
          resolve();
        } else if (this.died !== undefined) {
          clearTimeout(guard);
          this.waiting.delete(look);
          reject(new Error(`browser ${this.name} ${this.died} before ${what}`));
        }
      };
      this.waiting.add(look);
      look();
    });
  }

  /** Whether the tab's newest link asked its leader for the peers report, on. */
  get reporting(): boolean {
    const linked = this.asks.findLastIndex((ask) => ask.kind === "linked");
    return (
      linked >= 0 &&
      this.asks
        .slice(linked + 1)
        .some((ask) => ask.kind === "reported" && ask.report === "peers" && ask.on)
    );
  }

  report(): Promise<void> {
    return this.page.evaluate(() => globalThis.typist.report());
  }

  watch(note: string): Promise<void> {
    return this.page.evaluate((id) => globalThis.typist.watch(id), note);
  }

  /**
   * One keystroke: how its mutation ended (`resolved`, or `refused` with the refusal), or
   * `interrupted` with the death of its tab where the row was ending the tab, the tab then died as
   * planned, and the call's error is that death's. Any other failed evaluation is `failed` at once.
   */
  async type(note: string, text: string): Promise<string> {
    try {
      return await this.page.evaluate(([id, typed]) => globalThis.typist.type(id, typed), [
        note,
        text,
      ] as const);
    } catch (error) {
      const message = String(error).split("\n")[0] ?? "";
      const planned = this.planned;
      if (planned === undefined || !SHUTDOWN[planned].test(message)) return `failed ${message}`;
      return await this.until("its death", () => this.died !== undefined).then(
        () => (this.died === planned ? `interrupted ${planned}` : `failed ${message}`),
        () => `failed ${message}`,
      );
    }
  }
}

/** A keystroke the row typed, and how its mutation ended once it has. */
interface Keystroke {
  readonly token: string;
  readonly tab: Tab;
  readonly ended: Promise<string>;
  outcome: string | undefined;
}

/** `promise`, or a failure of the row once `ms` pass with no answer: a hang guard. */
function guarded<T>(what: string, promise: Promise<T>, ms = GUARD): Promise<T> {
  return new Promise((resolve, reject) => {
    const guard = setTimeout(() => reject(new Error(`browser: ${what} never answered`)), ms);
    promise.then(
      (value) => {
        clearTimeout(guard);
        resolve(value);
      },
      (error: unknown) => {
        clearTimeout(guard);
        reject(error);
      },
    );
  });
}

/** A whole keystroke the text holds: a device's name, its count, and the period that ends it. */
const TOKEN = /(chromiuma|chromiumb|webkitc)\d+\./y;

/**
 * The `browser` row: two Chromium devices and one WebKit device, each its store's worker on the
 * browser module, type into one note of the bench's application on a private local backend. One
 * Chromium device goes offline and back while its store stays open, the backend restarts under
 * the typists, and the other Chromium device's leader tab is closed and then crashed while a tab
 * beside it keeps typing (docs/spec/runtime/tabs.yaml, Leader). Each end comes once its tab's page
 * reported a keystroke's stage frame written while the keystroke is unanswered, so each death
 * strands a call the row saw staged (docs/spec/runtime/tabs.yaml, Stranded). Red where the
 * deployment's text is other than whole keystrokes, a keystroke staged or resolved is not on it
 * exactly once, any keystroke is there twice or by no typist, a keystroke was refused or its
 * evaluation failed other than by the end the row gave its tab, a tab that was not ended left a
 * keystroke unresolved, a tab ended otherwise than the row ended it or its end interrupted no
 * keystroke seen staged, or a device ends dead or showing other than the deployment's text. A
 * keystroke an ended tab invoked with no stage frame seen is outside Staged's promise: the row
 * counts it and judges only that it is there at most once.
 */
export class TypistsCheck {
  private readonly page: string;
  private readonly convex: string;
  private readonly functions: string;
  private readonly cache: string;
  private readonly typed: Keystroke[] = [];
  private readonly counts = new Map<string, number>();
  /** Each tab the row ended, how, and its keystrokes seen staged and unanswered at the end. */
  private readonly ends: { tab: Tab; death: Death; stranded: readonly Keystroke[] }[] = [];

  /** `page` the built page (`bench/tabs.config.ts`), `convex` the Convex CLI, `functions` the
   * application's functions directory, `cache` where its deploy project is written. */
  constructor(page: string, convex: string, functions: string, cache: string) {
    this.page = page;
    this.convex = convex;
    this.functions = functions;
    this.cache = cache;
  }

  async run(): Promise<boolean> {
    const backend = await Backend.open(`typists-${process.pid}`, this.convex, this.cache);
    const browsers: Browser[] = [];
    const contexts: BrowserContext[] = [];
    const scratch: string[] = [];
    let origin: Origin | undefined;
    try {
      scratch.push(await this.deploy(backend));
      const note = await this.called(backend, "mutation", "notes:create", {});
      if (typeof note !== "string") throw new Error(`notes:create answered ${String(note)}`);
      const served = await Origin.open(this.page, this.page);
      origin = served;
      const opened = await chromium.launch({ headless: true });
      browsers.push(opened);
      const [a, b] = [await opened.newContext(), await opened.newContext()];
      // WebKit gives OPFS, which the page's store opens on, only to a persistent context.
      const profile = mkdtempSync(join(tmpdir(), "typists-webkit-"));
      scratch.push(profile);
      const c = await webkit.launchPersistentContext(profile, { headless: true });
      contexts.push(a, b, c);
      const open = (name: string, context: BrowserContext) =>
        Tab.open(name, context, served, backend.url);
      // The first tab of a device takes its store's lock and leads it; a later one follows.
      const leader = await open("chromium a leader", a);
      const follower = await open("chromium a follower", a);
      const away = await open("chromium b", b);
      const safari = await open("webkit c", c);
      for (const tab of [leader, follower, away, safari]) await tab.watch(note);

      await this.rounds(note, [leader, follower, away, safari]);

      await b.setOffline(true);
      await away.until("offline", () => !away.state.connected);
      await this.rounds(note, [leader, follower, away, safari]);
      await b.setOffline(false);

      const restarted = backend.restart();
      await this.rounds(note, [leader, follower, away, safari]);
      await restarted;

      // The follower holds a listener of its peers report, asked of the leader over its link.
      await follower.report();
      await follower.until("its leader asked for peers", () => follower.reporting);

      // The leader closes with a staged keystroke of its own unanswered; its follower, the one tab
      // left, takes the store.
      await this.end(note, leader, "closed", () => leader.page.close({ runBeforeUnload: false }));
      await this.rounds(note, [follower, away, safari]);
      const took = this.type(note, follower).ended;
      const outcome = await guarded("the follower's keystroke after the close", took);
      if (outcome !== "resolved")
        throw new Error(
          `browser: the follower never took the store from the closed leader: ${outcome}`,
        );
      // A new leader starts with no listener of the tab's (docs/spec/runtime/client.yaml, Reports).
      await follower.until("its new leader asked for peers", () => follower.reporting);

      // The follower now leads alone; a new tab follows it, and the leader crashes.
      const last = await open("chromium a last", a);
      await last.watch(note);
      await this.rounds(note, [follower, last, away, safari]);
      const cdp = await a.newCDPSession(follower.page);
      await this.end(note, follower, "crashed", () => cdp.send("Page.crash"));
      await this.rounds(note, [last, away, safari]);

      // An interrupted keystroke waits out the guard for its tab's death, so the replies get two.
      await guarded(
        "every keystroke",
        Promise.all(this.typed.map((keystroke) => keystroke.ended)),
        2 * GUARD,
      );
      const devices = [last, away, safari];
      for (const tab of devices)
        await tab.until("settled", () => tab.state.connected && tab.state.inflight === 0);
      const held = await this.called(backend, "query", "notes:text", { id: note });
      const text = typeof held === "string" ? held : "";
      for (const tab of devices)
        await tab.until("the deployment's text", () => tab.answer === text).catch(() => undefined);
      return this.judged(text, devices);
    } finally {
      for (const context of contexts) await context.close().catch(() => undefined);
      for (const browser of browsers) await browser.close().catch(() => undefined);
      origin?.close();
      await backend.close();
      for (const dir of scratch) rmSync(dir, { recursive: true, force: true });
    }
  }

  /** `ROUNDS` rounds, each typing tab one keystroke a round, none waited for. */
  private async rounds(note: string, tabs: readonly Tab[]): Promise<void> {
    for (let round = 0; round < ROUNDS; round += 1) {
      for (const tab of tabs) this.type(note, tab);
      await pause(PACE);
    }
  }

  /** One keystroke of `tab`, a token no other keystroke types, kept with how its mutation ends. */
  private type(note: string, tab: Tab): Keystroke {
    const device = tab.name.split(" ").slice(0, 2).join("");
    const n = this.counts.get(device) ?? 0;
    this.counts.set(device, n + 1);
    const token = `${device}${n}.`;
    const keystroke: Keystroke = { token, tab, ended: tab.type(note, token), outcome: undefined };
    void keystroke.ended.then((outcome) => (keystroke.outcome = outcome));
    this.typed.push(keystroke);
    return keystroke;
  }

  /**
   * Ends `tab` by `death` through `kill` once its page reported a keystroke's stage frame written
   * while the keystroke is unanswered: a keystroke at a time until one is.
   */
  private async end(
    note: string,
    tab: Tab,
    death: Death,
    kill: () => Promise<unknown>,
  ): Promise<void> {
    const stranding = (key: Keystroke): boolean =>
      key.tab === tab && key.outcome === undefined && tab.staged.has(key.token);
    let stranded = this.typed.filter(stranding);
    for (let typed = 0; stranded.length === 0; typed += 1) {
      if (typed === ROUNDS)
        throw new Error(`browser: ${tab.name} staged no keystroke it left unanswered`);
      const keystroke = this.type(note, tab);
      void keystroke.ended.then(() => tab.wake());
      await tab.until(
        "a keystroke staged or answered",
        () => tab.staged.has(keystroke.token) || keystroke.outcome !== undefined,
      );
      stranded = stranding(keystroke) ? [keystroke] : [];
    }
    tab.planned = death;
    this.ends.push({ tab, death, stranded });
    kill().catch(() => undefined);
    await tab.until("its end", () => tab.died !== undefined).catch(() => undefined);
  }

  private judged(text: string, devices: readonly Tab[]): boolean {
    const held = new Map<string, number>();
    let unparsed = "";
    for (let at = 0; at < text.length;) {
      TOKEN.lastIndex = at;
      const token = TOKEN.exec(text)?.[0];
      if (token === undefined) {
        unparsed = text.slice(at, at + 24);
        break;
      }
      held.set(token, (held.get(token) ?? 0) + 1);
      at += token.length;
    }
    const missing: string[] = [];
    const doubled: string[] = [];
    const failed: string[] = [];
    let [resolved, staged, interrupted, unwitnessed, unreported] = [0, 0, 0, 0, 0];
    for (const keystroke of this.typed) {
      const { token, tab } = keystroke;
      const outcome = keystroke.outcome ?? "unanswered";
      const count = held.get(token) ?? 0;
      held.delete(token);
      const seen = tab.staged.has(token);
      if (seen) staged += 1;
      if (count > 1) doubled.push(token);
      // Staged promises a written call lands once whatever ends its tab (tabs.yaml, Stranded).
      if ((outcome === "resolved" || seen) && count === 0) missing.push(token);
      if (outcome === "resolved") resolved += 1;
      else if (this.ends.some((end) => end.tab === tab && `interrupted ${end.death}` === outcome)) {
        interrupted += 1;
        // A report sent before its tab's end need not arrive: no stage seen is no stage judged.
        if (!seen && tab.invoked.has(token)) unwitnessed += 1;
        else if (!seen) unreported += 1;
      } else failed.push(`${token} (${tab.name}) ${outcome}`);
    }
    const strangers = [...held.keys()];
    const landed =
      unparsed === "" && missing.length === 0 && doubled.length === 0 && strangers.length === 0;
    console.log(
      `gate browser keystrokes land once: ${landed ? "pass" : "FAIL"} (${this.typed.length} typed, ${staged} staged, ${resolved} resolved, ${interrupted} interrupted by their tab's end, of them ${unwitnessed} invoked with no stage seen and ${unreported} with no invocation seen; missing ${missing.join(" ") || "none"}, doubled ${doubled.join(" ") || "none"}, typed by none ${strangers.join(" ") || "none"}, unparsed ${JSON.stringify(unparsed)})`,
    );
    // A collaborative field the store holds only as a manifest is refused EMBEDDED_UNHELD offline
    // (docs/spec/runtime/client.yaml, Queried; docs/spec/fields/disclosure.yaml, Manifest).
    let offline = 0;
    const watched: string[] = [];
    for (const tab of [...devices, ...this.ends.map((end) => end.tab)])
      for (const { error, connected } of tab.refusals)
        if (!connected && error.startsWith("EMBEDDED_UNHELD ")) offline += 1;
        else watched.push(`${tab.name}: ${error}`);
    const clean = failed.length === 0 && watched.length === 0;
    console.log(
      `gate browser nothing refused or failed: ${clean ? "pass" : "FAIL"} (${failed.length + watched.length}: ${[...failed, ...watched].slice(0, 6).join("; ") || "none"}; ${offline} offline EMBEDDED_UNHELD watch refusals admitted)`,
    );
    const cut = ({ death, stranded }: (typeof this.ends)[number]): number =>
      stranded.filter((key) => key.outcome === `interrupted ${death}`).length;
    const witnessed = this.ends.every((end) => end.tab.died === end.death && cut(end) > 0);
    console.log(
      `gate browser each end strands a staged keystroke: ${witnessed ? "pass" : "FAIL"} (${this.ends.map((end) => `${end.tab.name} ${end.death} with ${end.stranded.length} staged unanswered, ${cut(end)} interrupted, seen ${end.tab.died ?? "alive"}`).join("; ")})`,
    );
    const agree = devices.every((tab) => tab.died === undefined && tab.answer === text);
    console.log(
      `gate browser devices agree: ${agree ? "pass" : "FAIL"} (deployment ${text.length} characters; ${devices.map((tab) => `${tab.name} ${tab.died !== undefined ? tab.died : tab.answer === text ? "same" : tab.answer === undefined ? "unanswered" : `${tab.answer?.length ?? "no"} characters`}`).join(", ")})`,
    );
    return landed && clean && witnessed && agree;
  }

  /** The application deployed to `backend`: the deploy project's directory. */
  private async deploy(backend: Backend): Promise<string> {
    mkdirSync(this.cache, { recursive: true });
    const project = mkdtempSync(join(this.cache, "typists-app-"));
    writeFileSync(
      join(project, "package.json"),
      JSON.stringify({ private: true, dependencies: { convex: "*" } }),
    );
    writeFileSync(
      join(project, "convex.json"),
      JSON.stringify({ functions: relative(project, this.functions) }),
    );
    await run(this.convex, ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"], {
      cwd: project,
      env: { ...process.env, ...backend.env },
      maxBuffer: 1 << 26,
    });
    return project;
  }

  /** What the deployment answers `path` called as `kind` with `args`, as plain Convex's HTTP API. */
  private async called(
    backend: Backend,
    kind: "query" | "mutation",
    path: string,
    args: Record<string, unknown>,
  ): Promise<unknown> {
    const response = await fetch(`${backend.url}/api/${kind}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ path, args, format: "json" }),
    });
    const body: unknown = await response.json();
    if (!record(body) || body.status !== "success")
      throw new Error(`${path} answered ${JSON.stringify(body).slice(0, 300)}`);
    return body.value;
  }
}
