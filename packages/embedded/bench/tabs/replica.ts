import { readFile, rm } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { extname, join, normalize } from "node:path";

import { getFunctionName, type FunctionReference } from "convex/server";
import type { ConnectionState } from "convex/browser";
import { convexToJson, type Value } from "convex/values";
import { chromium, webkit, type BrowserContext, type Page } from "playwright";

import type { EmbeddedConnectionState } from "../../src/client/connection";
import type { SessionState } from "../../src/peer/session";
import type { ReplicaPort } from "../linear/replica";
import { adapt } from "./app";
import type { Stranded as StrandedRule } from "../../../../docs/spec/runtime/tabs.yaml";

declare global {
  var asked: number | undefined;
}

/** A write whose own tab the device ended before its answer ({@link StrandedRule}). */
export class Stranded extends Error {}

const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".json": "application/json",
  ".wasm": "application/wasm",
};
/** Arguments as they cross to a tab: Convex's JSON encoding of its values, as text. */
const encoded = (args: Record<string, Value>): string => JSON.stringify(convexToJson(args));
const INDEX = '<!doctype html><meta charset="utf-8"><script type="module" src="/page.js"></script>';

/** One `ConnectionState` a tab's client handed `subscribeToConnectionState`, and when. */
export interface Observed {
  readonly at: number;
  readonly state: ConnectionState;
}

/** How a leader tab ends; suspending is Chromium's lifecycle freeze or WebKit's back-forward cache. */
export type Ending = "close" | "crash" | "suspend";

/** One failover: how the leader tab ended, and whether the tab that followed it took the store. */
export interface Promotion {
  readonly ending: Ending;
  /** Whether the follower's first request after its leader went was answered. */
  readonly promoted: boolean;
  readonly stranded: number;
  readonly unwarned: number;
  /** Why it was not: the request's refusal, or the tab's local state. */
  readonly error?: string;
  /** From the leader's end to that answer. */
  readonly ms: number;
}

/**
 * A browser device: a browser of its own on a profile of its own, so its origin's store is the
 * device's alone, serving the bench's application page (`bench/tabs/page.ts`, built by
 * `bench/tabs.config.ts`) to each of its tabs. The first tab to open leads the store and every
 * later one follows it; calls go to the newest tab. Its network goes down and up as the browser's
 * own (`setOffline`), which the page hears as `offline` and `online`.
 */
export class BrowserReplica implements ReplicaPort {
  refused: string | undefined;
  /** How often the calling tab's replication left `online`, once it had reached it. */
  drops = 0;
  private context: BrowserContext | undefined;
  private server: Server | undefined;
  private origin = "";
  /** The open tabs in the order they opened. */
  private readonly tabs: Page[] = [];
  /** The tabs the device itself ends, whose crash is no fault. */
  private readonly ending = new Set<Page>();
  private readonly states = new Map<Page, EmbeddedConnectionState>();
  /** Every `ConnectionState` the calling tab's client handed its subscriber, in order. */
  readonly convex: Observed[] = [];
  /** Where the calling tab's session stands, as it last moved. */
  shared: SessionState = { kind: "closed" };
  /** What the calling tab's `navigator.onLine` reads, which a reload loads with. */
  private onLine = true;
  private readonly answers = new Map<number, (answer: unknown) => void>();
  private readonly listeners = new Set<() => void>();
  private readonly errors: string[] = [];
  private watches = 0;
  private revived = false;

  constructor(
    private readonly browser: string,
    private readonly profile: string,
    /** The built page's directory. */
    private readonly built: string,
    private readonly url: string,
    /** The tabs the device opens: a leader, and followers after it. */
    private readonly count: number,
    /** The query each tab's page loads with (`bench/tabs/page.ts`). */
    private readonly search = "",
    /**
     * Whether `built` is an application's own build, whose `index.html` each tab loads and whose
     * page is driven through the client it publishes (`bench/tabs/app.ts`).
     */
    private readonly app = false,
  ) {}

  /**
   * Opens the device's tabs, one after another, replicating when `online`; with `unreachable` each
   * page's `navigator.onLine` reads `false` as its client opens, as a device that boots offline.
   */
  async open(online: boolean, unreachable = false): Promise<void> {
    this.onLine = !unreachable;
    for (let at = 0; at < this.count; at += 1) await this.add(online, unreachable);
  }

  /** Opens one more tab replicating, which follows the leader, and calls go to it. */
  follow(): Promise<void> {
    return this.add(true);
  }

  /** Opens a session of the calling tab's store (`bench/tabs/page.ts`, `Sharing`). */
  async share(): Promise<void> {
    await this.calling().evaluate(() => sharing.share());
  }

  /** Closes the calling tab's session. */
  async unshare(): Promise<void> {
    await this.calling().evaluate(() => sharing.unshare());
  }

  /** Resolves with the calling tab's session state once it satisfies `reached`. */
  sharing(reached: (state: SessionState) => boolean): Promise<SessionState> {
    return new Promise((resolve) => {
      const check = () => {
        if (!reached(this.shared)) return;
        this.listeners.delete(check);
        resolve(this.shared);
      };
      this.listeners.add(check);
      check();
    });
  }

  /**
   * The calling tab's `navigator.onLine` set to `online` and its `online` or `offline` event
   * dispatched, as the browser does when its network changes, with the network itself untouched.
   */
  async hint(online: boolean): Promise<void> {
    this.onLine = online;
    await this.calling().evaluate((online) => {
      Object.defineProperty(navigator, "onLine", { configurable: true, get: () => online });
      dispatchEvent(new Event(online ? "online" : "offline"));
    }, online);
  }

  async close(): Promise<void> {
    for (const page of this.tabs.slice().reverse()) await this.end(page);
  }

  async destroy(): Promise<void> {
    await this.close();
    await this.context?.close();
    this.context = undefined;
    this.server?.close();
    this.server = undefined;
    await rm(this.profile, { recursive: true, force: true });
  }

  mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, Value>,
  ): Promise<unknown> {
    const page = this.calling();
    return page
      .evaluate(
        ([name, held]) => {
          globalThis.asked = (globalThis.asked ?? 0) + 1;
          return tab.mutation(name, held).finally(() => {
            globalThis.asked = (globalThis.asked ?? 0) - 1;
          });
        },
        [getFunctionName(reference), encoded(args)] as const,
      )
      .catch((error: unknown) => {
        throw this.ending.has(page) ? new Stranded(String(error)) : error;
      });
  }

  query(reference: FunctionReference<"query">, args: Record<string, Value>): Promise<unknown> {
    return this.calling().evaluate(([name, held]) => tab.query(name, held), [
      getFunctionName(reference),
      encoded(args),
    ] as const);
  }

  /** Signs the calling tab in as `name`; resolves with whether the identity was admitted. */
  signIn(name: string): Promise<boolean> {
    return this.calling().evaluate((held) => tab.signIn(held), name);
  }

  /** Signs the calling tab out. */
  async signOut(): Promise<void> {
    await this.calling().evaluate(() => tab.signOut());
  }

  until(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    settled: (answer: unknown) => boolean,
  ): Promise<unknown> {
    return new Promise((resolve) => {
      const stop = this.watch(reference, args, (answer) => {
        if (!settled(answer)) return;
        stop();
        resolve(answer);
      });
    });
  }

  watch(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: unknown) => void,
  ): () => void {
    return this.watchOn(this.calling(), reference, args, answered);
  }

  watchOn(
    page: Page,
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: unknown) => void,
  ): () => void {
    this.watches += 1;
    const id = this.watches;
    this.answers.set(id, answered);
    void page
      .evaluate(([at, name, held]) => tab.watch(at, name, held), [
        id,
        getFunctionName(reference),
        encoded(args),
      ] as const)
      .catch((error: unknown) => this.note(`watch: ${String(error)}`));
    return () => {
      this.answers.delete(id);
      void page.evaluate((at) => tab.unwatch(at), id).catch(() => undefined);
    };
  }

  /**
   * Whether the device still owes a write. The store lives in the leader's worker, which answers
   * no field reads to a page, so a device owes one while its replication is not online and idle;
   * the check's verdict reads every value from the store offline either way.
   */
  stall(): Promise<string | undefined> {
    return Promise.resolve(undefined);
  }

  ahead(): Promise<boolean> {
    const replication = this.state()?.replication;
    return Promise.resolve(!(replication?.status === "online" && replication.sync === "idle"));
  }

  async idle(): Promise<void> {
    await this.reach(
      ({ replication }) => replication.status === "online" && replication.sync === "idle",
    );
  }

  /** The calling tab's connection state. */
  state(): EmbeddedConnectionState | undefined {
    const page = this.tabs.at(-1);
    return page === undefined ? undefined : this.states.get(page);
  }

  /** What the calling tab's connection says of why it is not replicating, and what its pages threw. */
  get fault(): string | undefined {
    const state = this.state();
    const said = this.errors.slice(-3);
    if (state !== undefined) {
      const held = state.local.status === "failed" ? state.local : state.replication;
      if ("error" in held) said.unshift(`${held.error.code}: ${held.error.message}`);
    }
    return said.length === 0 ? undefined : said.join("; ");
  }

  /** What the device's pages threw or logged as errors, in order. */
  get thrown(): readonly string[] {
    return this.errors;
  }

  /**
   * Loads the calling tab again, or navigates it to the page's address `at` when one is given, with
   * its client opening as the page loads, replicating with the deployment; resolves with the open's refusal (its code, or `untyped`, its name and message),
   * or `undefined` once it opened.
   */
  async reload(at?: number): Promise<string | undefined> {
    const page = this.calling();
    this.states.delete(page);
    this.convex.length = 0;
    const open = `open=${encodeURIComponent(this.url)}${at === undefined ? "" : `&at=${at}`}${this.onLine ? "" : "&offline"}`;
    await page.goto(`${this.origin}${this.search}${this.search === "" ? "?" : "&"}${open}`);
    return (await page.evaluate(() => globalThis.opening)) ?? undefined;
  }

  /**
   * The calling tab's page hidden and shown again in place, as a page entering and leaving the
   * back-forward cache hears it: its client suspends its worker and starts another.
   */
  async suspend(): Promise<void> {
    await this.calling().evaluate(() => {
      dispatchEvent(new Event("pagehide"));
      dispatchEvent(new Event("pageshow"));
    });
  }

  async before(source: string): Promise<void> {
    await (await this.launch()).addInitScript(source);
  }

  async crash(page: Page): Promise<void> {
    this.ending.add(page);
    const session = await (await this.launch()).newCDPSession(page);
    void session.send("Page.crash").catch(() => undefined);
  }

  /** The browser quits with its tabs open; the next tab relaunches it on the same profile and origin. */
  async quit(): Promise<void> {
    for (const page of this.tabs) this.ending.add(page);
    this.tabs.splice(0);
    this.states.clear();
    const context = this.context;
    this.context = undefined;
    this.revived = true;
    await context?.close();
  }

  /** The outbox frames the origin's localStorage holds, read from a page of its own. */
  async census(): Promise<number> {
    const page = await (await this.launch()).newPage();
    await page.goto(`${this.origin}census`);
    const staged = await page.evaluate(
      () =>
        Object.keys(localStorage).filter(
          (key) => key.includes(":outbox:") || /:stage:\d+:client:/.test(key),
        ).length,
    );
    await page.close();
    return staged;
  }

  /**
   * Deletes the origin's store files but the outbox's, as a build whose layout cannot read the
   * store empties it (storage/outbox.md, Recovery): the names it deleted.
   */
  async empty(): Promise<string[]> {
    const page = await (await this.launch()).newPage();
    await page.goto(`${this.origin}census`);
    const deleted = await page.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      const names: string[] = [];
      for await (const name of root.keys()) if (!name.includes("-outbox-")) names.push(name);
      for (const name of names) await root.removeEntry(name, { recursive: true });
      return names;
    });
    await page.close();
    return deleted;
  }

  async drop(page: Page): Promise<void> {
    this.ending.add(page);
    await page.close({ runBeforeUnload: false });
    this.forget(page);
  }

  async visitor(): Promise<Page> {
    const page = await (await this.launch()).newPage();
    await page.goto(`${this.origin}${this.search}`);
    return page;
  }

  /** The open tabs in the order they opened: the first leads while it stands. */
  get pages(): readonly Page[] {
    return this.tabs;
  }

  /** The calling tab, for a check that drives the application's own page. */
  get page(): Page {
    return this.calling();
  }

  /** What the calling tab's client's `connectionState()` answers now. */
  connection(): Promise<ConnectionState> {
    return this.calling().evaluate(() => tab.connection());
  }

  /** The browser's network off and on again, which the page hears as `offline` and `online`. */
  async reconnect(): Promise<void> {
    const context = await this.launch();
    await context.setOffline(true);
    await context.setOffline(false);
  }

  /** Takes the browser's network down or up, the page hearing `offline` or `online`. */
  async link(online: boolean): Promise<void> {
    await (await this.launch()).setOffline(!online);
  }

  /** Takes the browser's network down or up, resolving once the calling tab's replication says so. */
  async network(online: boolean): Promise<void> {
    await this.link(online);
    await this.reach(({ replication }) => replication.status === (online ? "online" : "offline"));
  }

  /**
   * Ends the leader tab while the calling tab follows it, and answers whether the follower took
   * the store: `probe` is a request on the calling tab, which its worker holds until a leader
   * answers it. A follower whose promotion failed has lost its client, so the device opens again
   * in fresh tabs; either way it ends with a leader and a newer follower that it calls.
   */
  async failover(ending: Ending, probe: () => Promise<unknown>): Promise<Promotion> {
    const [leader] = this.tabs;
    const follower = this.tabs.at(-1);
    if (leader === undefined || follower === undefined || leader === follower)
      throw new Error("a failover needs a leader tab and a tab following it");
    const how: Ending = ending === "crash" && this.browser !== "chromium" ? "close" : ending;
    const { stranded, unwarned } =
      how === "suspend" ? { stranded: 0, unwarned: 0 } : await this.leaving(leader);
    let error: string | undefined;
    if (how === "suspend") {
      const departed = await this.freeze(leader, true);
      if (!departed) error = "the suspended leader's worker did not depart";
    } else {
      this.ending.add(leader);
      if (how === "crash") {
        const crashed = leader.waitForEvent("crash");
        const session = await (await this.launch()).newCDPSession(leader);
        void session.send("Page.crash").catch(() => undefined);
        await crashed;
      }
      await leader.close({ runBeforeUnload: false });
    }
    this.forget(leader);
    const from = performance.now();
    try {
      await probe();
    } catch (refused) {
      error = String(refused).slice(0, 300);
    }
    const ms = performance.now() - from;
    const local = this.states.get(follower)?.local;
    if (local?.status === "failed") error ??= `${local.error.code}: ${local.error.message}`;
    if (error !== undefined) {
      await this.end(follower, true);
      await this.add(true);
    }
    if (how === "suspend") {
      await this.freeze(leader, false);
      this.tabs.push(leader);
    } else await this.add(true);
    return {
      ending: how,
      promoted: error === undefined,
      stranded,
      unwarned,
      ...(error === undefined ? {} : { error }),
      ms,
    };
  }

  async leaving(page: Page): Promise<{ stranded: number; unwarned: number }> {
    return page.evaluate(() => {
      const leaving = new Event("beforeunload", { cancelable: true });
      dispatchEvent(leaving);
      const stranded = globalThis.asked ?? 0;
      return { stranded, unwarned: leaving.defaultPrevented ? 0 : stranded };
    });
  }

  /** CDP's freeze fires neither lifecycle event: each is fired at the document, as a browser does. */
  private async freeze(page: Page, frozen: boolean): Promise<boolean> {
    const closing = frozen ? page.workers()[0]?.waitForEvent("close") : undefined;
    if (this.browser === "chromium") {
      const session = await (await this.launch()).newCDPSession(page);
      if (frozen) {
        await page.evaluate(() => document.dispatchEvent(new Event("freeze")));
        const departed = await closing?.then(
          () => true,
          () => false,
        );
        await session.send("Page.setWebLifecycleState", { state: "frozen" });
        return departed !== false;
      }
      await session.send("Page.setWebLifecycleState", { state: "active" });
      await page.evaluate(() => document.dispatchEvent(new Event("resume")));
      return true;
    }
    await page.evaluate((frozen) => {
      dispatchEvent(new Event(frozen ? "pagehide" : "pageshow"));
    }, frozen);
    return (
      (await closing?.then(
        () => true,
        () => false,
      )) !== false
    );
  }

  private async add(online: boolean, unreachable = false): Promise<void> {
    const context = await this.launch();
    const page = await context.newPage();
    page.on("pageerror", (error) => this.note(`page: ${error.message}`));
    page.on("crash", () => {
      if (!this.ending.has(page)) this.note("a tab crashed");
    });
    page.on("console", (message) => {
      if (message.type() === "error") this.note(`console: ${message.text()}`);
    });
    const moved = page.waitForNavigation();
    await page.evaluate((to) => location.replace(to), `${this.origin}${this.search}`);
    await moved;
    this.tabs.push(page);
    if (unreachable)
      await page.evaluate(() =>
        Object.defineProperty(navigator, "onLine", { configurable: true, get: () => false }),
      );
    await page.evaluate((url) => tab.open(url), online ? this.url : null);
  }

  /** Closes a tab's client and the tab; `quiet` for a tab whose client already failed. */
  private async end(page: Page, quiet = false): Promise<void> {
    this.ending.add(page);
    const closed = page.evaluate(() => tab.close());
    await (quiet ? closed.catch(() => undefined) : closed);
    await page.close();
    this.forget(page);
  }

  private forget(page: Page): void {
    const at = this.tabs.indexOf(page);
    if (at >= 0) this.tabs.splice(at, 1);
    this.states.delete(page);
  }

  private note(error: string): void {
    this.errors.push(error.slice(0, 300));
  }

  private calling(): Page {
    const page = this.tabs.at(-1);
    if (page === undefined) throw new Error("the browser device has no open tab");
    return page;
  }

  private observe(page: Page, state: EmbeddedConnectionState): void {
    const previous = this.states.get(page)?.replication.status;
    this.states.set(page, state);
    if (page !== this.tabs.at(-1)) return;
    const now = state.replication.status;
    if (previous === "online" && now !== "online" && now !== "closed") this.drops += 1;
    for (const listener of this.listeners) listener();
  }

  /** Resolves with the calling tab's state once it satisfies `reached`. */
  reach(reached: (state: EmbeddedConnectionState) => boolean): Promise<EmbeddedConnectionState> {
    return new Promise((resolve) => {
      const check = () => {
        const state = this.state();
        if (state === undefined || !reached(state)) return;
        this.listeners.delete(check);
        resolve(state);
      };
      this.listeners.add(check);
      check();
    });
  }

  /** The device's browser on its profile, and the server its tabs load the page from. */
  private async launch(): Promise<BrowserContext> {
    if (this.context !== undefined) return this.context;
    const kind =
      this.browser === "chromium" ? chromium : this.browser === "webkit" ? webkit : undefined;
    if (this.revived && kind !== undefined) {
      const again = await kind.launchPersistentContext(this.profile, { headless: true });
      await this.bind(again);
      this.context = again;
      return again;
    }
    const type =
      this.browser === "chromium" ? chromium : this.browser === "webkit" ? webkit : undefined;
    if (type === undefined)
      throw new Error(`a browser device runs in chromium or webkit, not ${this.browser}`);
    const root = normalize(this.built);
    const server = createServer((request, response) => {
      const path = (request.url ?? "/").split("?")[0] ?? "/";
      // The store's module shares its memory with its threads, which cross-origin isolation allows.
      response.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
      response.setHeader("Cross-Origin-Opener-Policy", "same-origin");
      response.setHeader("Cross-Origin-Resource-Policy", "same-origin");
      if (path === "/" && !this.app) {
        response.setHeader("Content-Type", "text/html");
        response.end(INDEX);
        return;
      }
      const file = normalize(join(root, path === "/" ? "index.html" : path));
      if (!file.startsWith(root)) {
        response.statusCode = 404;
        response.end();
        return;
      }
      readFile(file).then(
        (body) => {
          response.setHeader("Content-Type", TYPES[extname(file)] ?? "application/octet-stream");
          response.end(body);
        },
        () => {
          response.statusCode = 404;
          response.end();
        },
      );
    });
    this.server = server;
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (typeof address !== "object" || address === null)
      throw new Error("the page server has no port");
    this.origin = `http://127.0.0.1:${address.port}/`;
    const context = await type.launchPersistentContext(this.profile, { headless: true });
    await this.bind(context);
    const fresh = await context.newPage();
    await fresh.goto(`${this.origin}fresh`);
    await fresh.evaluate(async () => {
      localStorage.clear();
      const root = await navigator.storage.getDirectory();
      for await (const name of root.keys()) await root.removeEntry(name, { recursive: true });
    });
    await fresh.close();
    this.context = context;
    return context;
  }

  private async bind(context: BrowserContext): Promise<void> {
    // A page loaded while the calling tab's network hint was down reads it down as its scripts run.
    await context.addInitScript(() => {
      if (new URLSearchParams(location.search).has("offline"))
        Object.defineProperty(navigator, "onLine", { configurable: true, get: () => false });
    });
    if (this.app) await context.addInitScript(adapt);
    await context.exposeBinding("tabAnswered", (_source, id: number, answer: unknown) =>
      this.answers.get(id)?.(answer),
    );
    await context.exposeBinding("tabRefused", (_source, _id: number, error: string) => {
      this.refused = error;
    });
    await context.exposeBinding("tabState", ({ page }, state: EmbeddedConnectionState) =>
      this.observe(page, state),
    );
    await context.exposeBinding("tabShared", ({ page }, state: SessionState) => {
      if (page !== this.tabs.at(-1)) return;
      this.shared = state;
      for (const listener of this.listeners) listener();
    });
    await context.exposeBinding("tabConvex", ({ page }, state: ConnectionState) => {
      if (page !== this.tabs.at(-1)) return;
      this.convex.push({ at: performance.now(), state });
      for (const listener of this.listeners) listener();
    });
  }
}
