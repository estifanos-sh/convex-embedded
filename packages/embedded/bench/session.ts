import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { getFunctionName, makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Gate } from "./gate";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";
import type { Release } from "../../../docs/spec/sync/pages.yaml";
import type { Landing } from "../../../docs/spec/fields/disclosure.yaml";
import type { Cold as ColdRule } from "../../../docs/spec/runtime/shell.yaml";
import type { Handoff as HandoffRule } from "../../../docs/spec/runtime/tabs.yaml";
import type { Settled } from "../../../docs/spec/fields/log.yaml";
import type { Lag } from "../../../docs/spec/fields/sequencer.yaml";
import type { Held } from "../../../docs/spec/storage/opfs.md";
import type { Paginated } from "../../../docs/spec/queries/pagination.yaml";
import type { Released } from "../../../docs/spec/sync/driver.yaml";

/** The notes demo as the session drives it: its deployment, its build, and the hop's port. */
export interface Demo {
  /** The private backend the demo's functions are deployed to. */
  readonly url: string;
  /** The demo's production build, made against `http://127.0.0.1:PORT` (`run.ts`). */
  readonly built: string;
  /** The port the build's deployment URL names, where the hop listens. */
  readonly port: number;
}

/** A document of the demo as `documents:read` answers it. */
interface Summary {
  readonly _id: string;
  readonly slug: string;
  readonly title: string;
  readonly updatedAt: number;
}

/** What the session wrote to one document, which the device and the deployment must both show. */
interface Written {
  readonly slug: string;
  /** The words written into its title, each of which must stand in it exactly once. */
  readonly words: string[];
  likes: number;
  deleted: boolean;
  /** The `updatedAt` values a writer patched in, one of which must stand if any. */
  readonly stamps: number[];
}

/** One step's report: its time, the events that ended it, and what it found. */
interface Step {
  readonly name: string;
  readonly ms: number;
  readonly dials: number;
  /** The `ConnectionState`s the calling tab's client handed its subscriber during the step. */
  readonly states: number;
  readonly events: readonly string[];
  readonly connection: {
    readonly connected: boolean;
    readonly count: number;
    readonly carried: number;
  };
  readonly failures: readonly string[];
}

const READ = makeFunctionReference<"query">("documents:read");
const LIST = makeFunctionReference<"query">("documents:list");
const SEARCH = makeFunctionReference<"query">("documents:search");
const META = makeFunctionReference<"query">("meta:get");
const WRITE = makeFunctionReference<"mutation">("documents:write");
const DELETE = makeFunctionReference<"mutation">("documents:del");
const LIKES = makeFunctionReference<"mutation">("meta:updateLikes");

/** The documents the session creates and audits, which one `documents:read` holds. */
const DOCUMENTS = 60;
/** Documents beside them that only lengthen the list, to several of the demo's 32-row pages. */
const FILLER = 100;
/**
 * What a page may log and still be green: the browser's own line when a socket's connection
 * ends, which no page code threw, and WebKit's typed `StoreHeldError` when a store worker ended
 * without departing, which the next call opens again ({@link Held}).
 */
export const EXPECTED =
  /^console: (WebSocket connection to '[^']*' failed|Failed to load resource|ConvexEmbeddedStoreHeldError)/;
/** The largest page `documents:read` answers, which holds every document of a session. */
const READ_LIMIT = 64;
/** The documents the page's own button creates offline, each titled as it is created. */
const BURST = 40;

/**
 * The `session` product check (browsers): a day in the life of the notes demo
 * (`demos/notes/web`), its production build (service worker, offline shell, precache) served as
 * an application's host serves it, on one profile and one deployment's data throughout, the
 * demo's own functions deployed to a private backend (`run.ts`) reached only through a hop
 * (`gate.ts`). The device is driven through the client its page publishes
 * (`bench/tabs/app.ts`) and, for its search and its list, through its own UI:
 *
 * 1. `online`: the first load; `DOCUMENTS` documents created and one liked.
 * 2. `offline`: the browser's network and the hop go down, and the page reloads offline: it must
 *    boot from the shell and read its store ({@link ColdRule}).
 * 3. `edits`: offline, two title edits and two likes of one document, an edit and then a delete of
 *    another, title edits of two more, a plain `updatedAt` patch of a fifth, a new document, and
 *    a burst of `BURST` documents made by the page's own button, each titled through its input.
 * 4. `return`: the network returns with the hop holding the first dial's upgrade unanswered,
 *    which `connectionState()` must read unconnected, then carrying it through ({@link Released});
 *    while the device syncs its offline writes, a plain Convex client edits the titles of two of
 *    the same documents, likes the first and patches the fifth's `updatedAt`, and the page types
 *    into the title of each burst document: a field the device holds only as a manifest is
 *    waited for online, never refused ({@link Landing}).
 * 5. `hosted`: online, the device and that client edit the titles of the same two documents and
 *    like the first at once.
 * 6. `search`: the device's search finds the edited documents as the deployment's does, the
 *    page's search lists them, and the page's list loads every page: exactly the deployment's
 *    documents, each once, in its order.
 * 7. `handoff`: a second tab opens, the first closes ({@link HandoffRule}), and the page
 *    reloads.
 *
 * After each step: every write stands exactly once (each title word once, a deleted document
 * gone, likes summed), the device's documents equal the deployment's once idle and once a watch
 * of each shows every write, another writer's rendering after its call answers ({@link Lag})
 * (offline, the session's own record of them), `connectionState()` reads connected exactly when
 * the hop carries a connection, every watched query and the page's list answer, and nothing was
 * thrown or logged as an error on the page. Each step's milliseconds and events are reported,
 * never bounded; each wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes
 * `PREFIX.backend.SCALE.session.json` and exits 1 when red.
 */
export class SessionCheck {
  private readonly tag = crypto.randomUUID().replaceAll("-", "").slice(0, 8);
  private readonly prefix = `session-${this.tag}-`;
  private readonly hosted: ConvexHttpClient;
  private readonly gate: Gate;
  private readonly written = new Map<string, Written>();
  private readonly steps: Step[] = [];
  /** The documents the client creates offline beside the page's burst. */
  private readonly burst: Written[] = [];
  /** The session's words: each a token of its own, so a search and a count find exactly it. */
  private words = 0;
  private thrown = 0;
  private viewing: (() => void)[] = [];
  /** Notes an event of the running step. */
  private note: (what: string) => void = () => undefined;
  private device: BrowserReplica | undefined;

  constructor(
    private readonly setting: Setting,
    private readonly browser: string,
    private readonly demo: Demo,
  ) {
    this.hosted = new ConvexHttpClient(demo.url);
    this.gate = new Gate(new URL(demo.url), "hang");
  }

  async run(): Promise<void> {
    const { scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "session", this.browser);
    verdict.watch();
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the session stalled past its guard at ${stage}`),
      guardMs,
    );
    const started = performance.now();
    await this.gate.open(this.demo.port);
    this.gate.raise();
    const device = new BrowserReplica(
      this.browser,
      join(stores, `session-${this.tag}`),
      this.demo.built,
      `http://127.0.0.1:${this.demo.port}`,
      1,
      "",
      true,
    );
    this.device = device;
    const steps: [string, () => Promise<string[]>, boolean][] = [
      ["online", () => this.online(device), true],
      ["offline", () => this.offline(device), false],
      ["edits", () => this.edits(device), false],
      ["return", () => this.returned(device), true],
      ["hosted", () => this.concurrent(device), true],
      ["search", () => this.search(device), true],
      ["handoff", () => this.handoff(device), true],
    ];
    for (const [name, step, online] of steps) {
      stage = name;
      await this.step(device, name, step, online);
    }
    clearTimeout(guard);
    await device.destroy();
    this.gate.close();
    const failures = this.steps.flatMap(({ name, failures }) =>
      failures.map((failure) => `${name}: ${failure}`),
    );
    for (const failure of failures) console.error(`session ${this.browser}: ${failure}`);
    const row: Row = {
      browser: this.browser,
      scale,
      subject: "embedded",
      workload: "session",
      phase: "once",
      ops: this.steps.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.session.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(
        path,
        JSON.stringify(
          {
            browser: this.browser,
            rows: [row],
            scale,
            steps: this.steps,
            check: { pass: failures.length === 0, failures },
          },
          null,
          2,
        ),
      );
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Runs one step, then audits the device and the deployment, and records both. */
  private async step(
    device: BrowserReplica,
    name: string,
    run: () => Promise<string[]>,
    online: boolean,
  ): Promise<void> {
    const from = performance.now();
    const dials = this.gate.dials;
    const events: string[] = [];
    const at = (what: string) => events.push(`+${Math.round(performance.now() - from)} ms ${what}`);
    this.note = at;
    let failures: string[];
    try {
      failures = await run();
      at("step done");
      failures.push(...(await this.audit(device, online, at)));
    } catch (error) {
      failures = [`threw: ${Verdict.message(error)}`];
    }
    const ms = performance.now() - from;
    for (const dialed of this.gate.dialed.slice(dials))
      events.push(`+${Math.round(dialed - from)} ms a dial reached the hop`);
    const read = await device.connection().catch(() => undefined);
    const states = device.convex.filter((observed) => observed.at >= from).length;
    const step: Step = {
      name,
      ms,
      dials: this.gate.dials - dials,
      states,
      events,
      connection: {
        connected: read?.isWebSocketConnected ?? false,
        count: read?.connectionCount ?? 0,
        carried: this.gate.carried,
      },
      failures,
    };
    this.steps.push(step);
    console.log(
      `session ${this.browser} ${name}: ${failures.length === 0 ? "green" : `${failures.length} red`}, ${ms.toFixed(0)} ms, ${step.dials} dials, ${states} states handed, connected ${step.connection.connected} count ${step.connection.count} carried ${step.connection.carried}`,
    );
    for (const event of events) console.log(`  ${event}`);
    for (const failure of failures) console.log(`  red: ${failure}`);
  }

  private async online(device: BrowserReplica): Promise<string[]> {
    const failures: string[] = [];
    if (!(await this.within(device.open(true), "the first load", failures))) return failures;
    for (let n = 0; n < FILLER; n += 1)
      await device.mutation(WRITE, { slug: `fill-${this.tag}-${n}`, title: `Filler ${n}` });
    for (let n = 0; n < DOCUMENTS; n += 1) await this.create(device, n);
    this.note(`${DOCUMENTS + FILLER} documents created`);
    failures.push(...(await this.view(device)));
    const first = this.document(0);
    if (first === undefined) return ["no document to like"];
    await device.mutation(LIKES, { id: await this.id(device, first), delta: 1 });
    first.likes += 1;
    return failures;
  }

  private async offline(device: BrowserReplica): Promise<string[]> {
    const failures: string[] = [];
    await this.within(device.idle(), "idle before going offline", failures);
    await this.within(
      device.page.evaluate(() => navigator.serviceWorker.ready.then(() => undefined)),
      "the shell's service worker",
      failures,
    );
    this.note("the shell's service worker ready");
    await device.hint(false);
    this.note("the network hint down");
    await device.link(false);
    this.note("the browser's network down");
    this.gate.lower();
    this.note("the hop down");
    await this.within(
      device.reach(({ replication }) => replication.status !== "online"),
      "leaving online",
      failures,
    );
    this.note(`replication ${device.state()?.replication.status}`);
    const dials = this.gate.dials;
    const refusal = await device.reload();
    this.note("reloaded");
    failures.push(...(await this.view(device)));
    failures.push(...refused("the offline reload", refusal));
    if (refusal === undefined)
      await this.within(
        device.reach(({ local }) => local.status === "ready"),
        "the offline reload's store",
        failures,
      );
    const shell = await device.page.evaluate(() => navigator.serviceWorker.controller !== null);
    if (!shell) failures.push("the offline page is not controlled by the shell's service worker");
    if (this.gate.dials > dials)
      failures.push(`the device dialed ${this.gate.dials - dials} times while offline`);
    return failures;
  }

  private async edits(device: BrowserReplica): Promise<string[]> {
    const [twice, removed, first, second, stamped] = [0, 1, 2, 3, 4].map((n) => this.document(n));
    if (!twice || !removed || !first || !second || !stamped) return ["no documents to edit"];
    await this.append(device, twice);
    await this.append(device, twice);
    for (let like = 0; like < 2; like += 1) {
      await device.mutation(LIKES, { id: await this.id(device, twice), delta: 1 });
      twice.likes += 1;
    }
    await this.append(device, removed);
    await device.mutation(DELETE, { id: await this.id(device, removed) });
    removed.deleted = true;
    await this.append(device, first);
    await this.append(device, second);
    const stamp = 1_000_000 + stamped.stamps.length;
    await device.mutation(WRITE, { id: await this.id(device, stamped), updatedAt: stamp });
    stamped.stamps.push(stamp);
    await this.create(device, DOCUMENTS);
    for (let n = 0; n < BURST; n += 1) {
      await device.page.getByLabel("Create document").click();
      await this.retitle(device, `b${n}`);
      await device.page.getByLabel("Document title").press("Enter");
      await device.page.keyboard.type(`body ${n}`);
      const slug = `burst-${this.tag}-${n}`;
      const word = this.word();
      this.burst.push({ slug, words: [word], likes: 0, deleted: false, stamps: [] });
      await device.mutation(WRITE, { slug, title: `Burst ${n} ${word}` });
    }
    this.note(`${BURST} documents created and titled by the page, ${BURST} by the client`);
    return [];
  }

  /** Types ` word` at the end of the selected document's title, as a user does. */
  private async retitle(device: BrowserReplica, word: string): Promise<void> {
    const input = device.page.getByLabel("Document title");
    await input.click();
    await input.press("End");
    await input.pressSequentially(` ${word}`);
  }

  private async returned(device: BrowserReplica): Promise<string[]> {
    const failures: string[] = [];
    const held = this.gate.failures + 1;
    await device.link(true);
    await device.hint(true);
    await this.within(this.gate.failing(held), "the device's first dial", failures);
    const hanging = await device.connection();
    if (hanging.isWebSocketConnected)
      failures.push(
        `connectionState() read connected while the hop held the upgrade unanswered: ${JSON.stringify(hanging)}`,
      );
    this.gate.release();
    const rows = device.page.locator(".documentList .documentRow", { hasText: /Untitled b\d/ });
    await Promise.all([
      this.hostedEdits(),
      (async () => {
        for (let n = 0; n < BURST; n += 1) {
          await rows.nth(n).click();
          await this.retitle(device, `o${n}`);
        }
      })(),
      (async () => {
        for (const written of this.burst) {
          try {
            await this.append(device, written);
          } catch (error) {
            failures.push(
              `a title edit of ${written.slug} as it syncs threw: ${Verdict.message(error)}`,
            );
          }
        }
      })(),
    ]);
    await this.within(device.idle(), "idle after the burst", failures);
    for (const written of this.burst) {
      try {
        await this.append(device, written);
      } catch (error) {
        failures.push(`a title edit of ${written.slug} once idle threw: ${Verdict.message(error)}`);
      }
    }
    return failures;
  }

  /** {@link Settled}: a pushed field renders on the deployment after its push answers. */
  private counted(id: string, likes: number): Promise<void> {
    const live = new ConvexClient(this.demo.url);
    return new Promise((resolve) => {
      const stop = live.onUpdate(META, { id }, (answer) => {
        if (likesOf(answer) !== likes) return;
        stop();
        void live.close().then(resolve);
      });
    });
  }

  /** {@link Lag}: another writer's title edit renders on the deployment after its call answers. */
  private shown(): Promise<void> {
    const live = new ConvexClient(this.demo.url);
    return new Promise((resolve) => {
      const stop = live.onUpdate(READ, { prefix: this.prefix, limit: READ_LIMIT }, (answer) => {
        if (this.held("the deployment", rows(answer)).length > 0) return;
        stop();
        void live.close().then(resolve);
      });
    });
  }

  /** Online, the device and the deployment edit the same documents at once. */
  private async concurrent(device: BrowserReplica): Promise<string[]> {
    const [twice, , first, second] = [0, 1, 2, 3].map((n) => this.document(n));
    if (!twice || !first || !second) return ["no documents to edit"];
    const [mine, theirs] = await Promise.all([this.id(device, twice), this.hostedId(twice)]);
    await Promise.all([
      this.append(device, first),
      this.prepend(first),
      this.append(device, second),
      this.prepend(second),
      device.mutation(LIKES, { id: mine, delta: 1 }).then(() => (twice.likes += 1)),
      this.hosted.mutation(LIKES, { id: theirs, delta: 1 }).then(() => (twice.likes += 1)),
    ]);
    return [];
  }

  /** The deployment's edits of the documents the device edited offline. */
  private async hostedEdits(): Promise<void> {
    const [twice, , first, second, stamped] = [0, 1, 2, 3, 4].map((n) => this.document(n));
    if (!twice || !first || !second || !stamped) throw new Error("no documents to edit");
    await Promise.all([
      this.prepend(first),
      this.prepend(second),
      this.hosted
        .mutation(LIKES, { id: await this.hostedId(twice), delta: 1 })
        .then(() => (twice.likes += 1)),
      this.hostedId(stamped).then(async (id) => {
        const stamp = 2_000_000 + stamped.stamps.length;
        await this.hosted.mutation(WRITE, { id, updatedAt: stamp });
        stamped.stamps.push(stamp);
      }),
    ]);
  }

  private async search(device: BrowserReplica): Promise<string[]> {
    const failures: string[] = [];
    const { settleMs } = this.setting;
    await this.within(device.idle(), "idle before searching", failures);
    for (const n of [0, 2, 3]) {
      const written = this.document(n);
      const word = written?.words.at(-1);
      if (written === undefined || word === undefined) continue;
      const args = { query: word, paginationOpts: { numItems: 8, cursor: null } };
      let here: unknown;
      let there: unknown;
      const answered = await Promise.all([
        this.within(
          device.query(SEARCH, args).then((answer) => (here = answer)),
          `the device's search for ${word}`,
          failures,
        ),
        this.within(
          this.hosted.query(SEARCH, args).then((answer) => (there = answer)),
          `the deployment's search for ${word}`,
          failures,
        ),
      ]);
      if (answered.includes(false)) return failures;
      const found = (answer: unknown) => pageOf(answer).map(({ slug }) => slug);
      if (JSON.stringify(found(here)) !== JSON.stringify(found(there)))
        failures.push(
          `the device's search for ${word} found ${JSON.stringify(found(here))}, the deployment's ${JSON.stringify(found(there))}`,
        );
      if (!found(here).includes(written.slug))
        failures.push(`the device's search for ${word} missed ${written.slug}`);
    }
    const page = device.page;
    const term = this.document(2)?.words.at(0);
    if (term !== undefined) {
      await page.getByLabel("Search documents").fill(term);
      const listed = await page
        .locator(".documentRow", { hasText: term })
        .first()
        .waitFor({ timeout: settleMs })
        .then(
          () => true,
          () => false,
        );
      if (!listed) failures.push(`the page's search for ${term} listed nothing`);
      await page.getByLabel("Search documents").fill("");
    }
    let hosted: string[] = [];
    const counted = this.hostedList().then((ids) => (hosted = ids));
    if (!(await this.within(counted, "the deployment's list", failures))) return failures;
    const total = hosted.length;
    let rows = await page.locator(".documentList .documentRow").count();
    const before = rows;
    let scrolls = 0;
    while (rows < total) {
      await page.locator(".documentListEnd").scrollIntoViewIfNeeded();
      const grew = await page
        .locator(".documentList .documentRow")
        .nth(rows)
        .waitFor({ state: "attached", timeout: settleMs })
        .then(
          () => true,
          () => false,
        );
      if (!grew) break;
      scrolls += 1;
      rows = await page.locator(".documentList .documentRow").count();
      this.note(`the list shows ${rows} rows`);
    }
    this.note(
      `the list grew from ${before} to ${rows} of ${total} documents, ${Math.ceil(rows / 32)} pages, over ${scrolls} scrolls`,
    );
    let shown: string[] = [];
    const read = page
      .locator(".documentList .documentRow")
      .evaluateAll((elements) => elements.map((element) => element.getAttribute("data-document")))
      .then((ids) => (shown = ids.flatMap((id) => id ?? [])));
    if (!(await this.within(read, "the page's list", failures))) return failures;
    failures.push(...listed(shown, hosted));
    return failures;
  }

  private async handoff(device: BrowserReplica): Promise<string[]> {
    const failures: string[] = [];
    await device.follow();
    const promotion = await device.failover("close", () =>
      device.query(READ, { prefix: this.prefix, limit: READ_LIMIT }),
    );
    const held = promotion.error?.includes("ConvexEmbeddedStoreHeldError") === true;
    if (held) this.note("the tab that followed met the store held; the next call opens it");
    else if (!promotion.promoted)
      failures.push(`the tab that followed did not take the store: ${promotion.error}`);
    failures.push(...refused("the reload", await device.reload()));
    failures.push(...(await this.view(device)));
    return failures;
  }

  /**
   * The session's documents held as the application's view of them holds them: the device keeps
   * only what a watch it holds disclosed ({@link Release}), so a page that loads holds
   * them again.
   */
  private async view(device: BrowserReplica): Promise<string[]> {
    for (const stop of this.viewing) stop();
    const views: [ReturnType<typeof makeFunctionReference<"query">>, Record<string, Value>][] = [
      [READ, { prefix: this.prefix, limit: READ_LIMIT }],
    ];
    for (const n of [0, 1, 2, 3, 4]) {
      const written = this.document(n);
      if (written !== undefined && !written.deleted)
        views.push([META, { id: await this.id(device, written) }]);
    }
    const failures: string[] = [];
    this.viewing = [];
    for (const [reference, args] of views) {
      const answered = new Promise<void>((resolve) => {
        this.viewing.push(device.watch(reference, args, () => resolve()));
      });
      await this.within(answered, `the view of ${getFunctionName(reference)}`, failures);
    }
    this.note("the session's view answered");
    return failures;
  }

  /**
   * What must hold after every step: the writes, the device against the deployment, the
   * connection against the hop, every watched query and the page's list, and the page's errors.
   */
  private async audit(
    device: BrowserReplica,
    online: boolean,
    at: (what: string) => void,
  ): Promise<string[]> {
    const failures: string[] = [];
    const listing = { prefix: this.prefix, limit: READ_LIMIT };
    if (online) {
      if (await this.within(device.idle(), "online and idle", failures)) at("online and idle");
      if (await this.within(this.shown(), "the deployment's writes", failures))
        at("the deployment shows every write");
      const showing = (answer: unknown) => this.held("the device", rows(answer)).length === 0;
      if (await this.within(device.until(READ, listing, showing), "the device's writes", failures))
        at("the device shows every write");
    }
    const mine = rows(await device.query(READ, listing));
    at("device read");
    failures.push(...this.held("the device", mine));
    for (const written of this.written.values()) {
      if (written.deleted || written.likes === 0) continue;
      const id = mine.find(({ slug }) => slug === written.slug)?._id;
      if (id === undefined) continue;
      if (online) {
        await this.within(this.counted(id, written.likes), "the deployment's likes", failures);
        await this.within(
          device.until(META, { id }, (answer) => likesOf(answer) === written.likes),
          "the device's likes",
          failures,
        );
      }
      const likes = likesOf(await device.query(META, { id }));
      if (likes !== written.likes)
        failures.push(
          `the device counts ${likes} likes of ${written.slug}, ${written.likes} written`,
        );
      if (!online) continue;
      const theirs = likesOf(await this.hosted.query(META, { id }));
      if (theirs !== written.likes)
        failures.push(
          `the deployment counts ${theirs} likes of ${written.slug}, ${written.likes} written`,
        );
    }
    if (online) {
      const theirs = rows(
        await this.hosted.query(READ, { prefix: this.prefix, limit: READ_LIMIT }),
      );
      failures.push(...this.held("the deployment", theirs));
      const shown = (list: readonly Summary[]) =>
        JSON.stringify(
          list
            .map(({ _id, slug, title, updatedAt }) => ({ _id, slug, title, updatedAt }))
            .sort((left, right) => left.slug.localeCompare(right.slug)),
        );
      if (shown(mine) !== shown(theirs)) {
        const differ = mine.filter(
          (row) => shown([row]) !== shown(theirs.filter(({ slug }) => slug === row.slug)),
        );
        failures.push(
          `the device's ${mine.length} documents differ from the deployment's ${theirs.length}: ${JSON.stringify(differ.slice(0, 3))}`,
        );
      }
    }
    const read = await device.connection();
    const carried = this.gate.carried;
    if (online && (!read.isWebSocketConnected || carried === 0))
      failures.push(
        `idle online, connectionState() reads connected ${read.isWebSocketConnected} while the hop carries ${carried} connections`,
      );
    if (!online && (read.isWebSocketConnected || carried > 0))
      failures.push(
        `offline, connectionState() reads connected ${read.isWebSocketConnected} while the hop carries ${carried} connections`,
      );
    const watched: [
      string,
      ReturnType<typeof makeFunctionReference<"query">>,
      Record<string, Value>,
    ][] = [
      ["documents:read", READ, { prefix: this.prefix, limit: READ_LIMIT }],
      ["documents:list", LIST, { paginationOpts: { numItems: 32, cursor: null } }],
    ];
    const liked = mine.find(({ slug }) => slug === this.document(0)?.slug);
    if (liked !== undefined) watched.push(["meta:get", META, { id: liked._id }]);
    for (const [name, reference, args] of watched)
      await this.within(
        device.until(reference, args, () => true),
        `the watch of ${name}`,
        failures,
      );
    at("every watch answered");
    const listed = await Promise.all([
      device.page
        .getByText("Loading documents")
        .waitFor({ state: "detached", timeout: this.setting.settleMs }),
      device.page
        .locator(".documentList .documentRow")
        .first()
        .waitFor({ state: "attached", timeout: this.setting.settleMs }),
    ]).then(
      () => true,
      () => false,
    );
    if (!listed) failures.push("the page's document list never answered");
    else at("the page's list answered");
    const logged = device.thrown.slice(this.thrown);
    this.thrown = device.thrown.length;
    const thrown = logged.filter((line) => !EXPECTED.test(line));
    for (const line of logged.filter((line) => EXPECTED.test(line)))
      at(`the page logged: ${line.slice(0, 120)}`);
    if (thrown.length > 0) failures.push(`the page threw or logged: ${thrown.join(" | ")}`);
    const alerts = await device.page.getByRole("alert").allTextContents();
    if (alerts.length > 0) failures.push(`the page shows: ${alerts.join(" | ")}`);
    if (device.refused !== undefined) {
      failures.push(`a watch was refused: ${device.refused}`);
      device.refused = undefined;
    }
    return failures;
  }

  /** What `documents` must show of the session's writes, each landed exactly once. */
  private held(where: string, documents: readonly Summary[]): string[] {
    const failures: string[] = [];
    const bySlug = new Map<string, Summary[]>();
    for (const document of documents)
      bySlug.set(document.slug, [...(bySlug.get(document.slug) ?? []), document]);
    for (const written of this.written.values()) {
      const found = bySlug.get(written.slug) ?? [];
      if (written.deleted) {
        if (found.length > 0) failures.push(`${where} still holds deleted ${written.slug}`);
        continue;
      }
      const [document, ...more] = found;
      if (document === undefined) {
        failures.push(`${where} lost ${written.slug}`);
        continue;
      }
      if (more.length > 0) failures.push(`${where} holds ${written.slug} ${found.length} times`);
      const words = document.title.split(/\s+/);
      for (const word of written.words) {
        const count = words.filter((held) => held === word).length;
        if (count !== 1)
          failures.push(
            `${where} holds ${word} ${count} times in ${written.slug}: ${document.title}`,
          );
      }
      if (written.stamps.length > 0 && !written.stamps.includes(document.updatedAt))
        failures.push(
          `${where} holds updatedAt ${document.updatedAt} for ${written.slug}, none of ${written.stamps.join(", ")}`,
        );
    }
    const strangers = documents.filter(({ slug }) => !this.written.has(slug));
    if (strangers.length > 0)
      failures.push(`${where} holds ${strangers.length} documents never written`);
    return failures;
  }

  private async create(device: BrowserReplica, n: number): Promise<void> {
    const slug = `${this.prefix}${String(n).padStart(3, "0")}`;
    const word = this.word();
    this.written.set(slug, { slug, words: [word], likes: 0, deleted: false, stamps: [] });
    await device.mutation(WRITE, { slug, title: `Session note ${n} ${word}` });
  }

  /** A device's title edit: a word of its own appended to the title the device shows. */
  private async append(device: BrowserReplica, written: Written): Promise<void> {
    const [document] = rows(await device.query(READ, { slug: written.slug }));
    if (document === undefined) throw new Error(`the device lost ${written.slug}`);
    const word = this.word();
    written.words.push(word);
    await device.mutation(WRITE, {
      id: document._id,
      splices: [{ index: Array.from(document.title).length, delete: 0, insert: ` ${word}` }],
    });
  }

  /** The deployment's title edit: a word of its own at the title's start. */
  private async prepend(written: Written): Promise<void> {
    const word = this.word();
    written.words.push(word);
    await this.hosted.mutation(WRITE, {
      id: await this.hostedId(written),
      splices: [{ index: 0, delete: 0, insert: `${word} ` }],
    });
  }

  private word(): string {
    this.words += 1;
    return `w${this.tag}x${this.words}`;
  }

  private document(n: number): Written | undefined {
    return this.written.get(`${this.prefix}${String(n).padStart(3, "0")}`);
  }

  private async id(device: BrowserReplica, written: Written | undefined): Promise<string> {
    const [document] = rows(await device.query(READ, { slug: written?.slug ?? "" }));
    if (document === undefined) throw new Error(`the device holds no ${written?.slug}`);
    return document._id;
  }

  private async hostedId(written: Written): Promise<string> {
    const [document] = rows(await this.hosted.query(READ, { slug: written.slug }));
    if (document === undefined) throw new Error(`the deployment holds no ${written.slug}`);
    return document._id;
  }

  /** The ids of every document the deployment holds, in the order the demo's list reads them. */
  private async hostedList(): Promise<string[]> {
    const ids: string[] = [];
    let cursor: string | null = null;
    for (;;) {
      const answer: unknown = await this.hosted.query(LIST, {
        paginationOpts: { numItems: 64, cursor },
      });
      ids.push(...pageOf(answer).map(({ _id }) => _id));
      const next = Object(answer);
      if (next.isDone === true || typeof next.continueCursor !== "string") return ids;
      cursor = next.continueCursor;
    }
  }

  /** Whether `waited` settled within the settle bound; a red naming `what` when not. */
  private async within(
    waited: Promise<unknown>,
    what: string,
    failures: string[],
  ): Promise<boolean> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const settled = await Promise.race([
      waited.then(() => true),
      new Promise<boolean>((resolve) => {
        timer = setTimeout(() => resolve(false), this.setting.settleMs);
      }),
    ]);
    clearTimeout(timer);
    if (!settled)
      failures.push(
        `${what} did not settle within ${this.setting.settleMs} ms: ${JSON.stringify(this.device?.state())}${this.device?.fault === undefined ? "" : `, ${this.device.fault}`}`,
      );
    return settled;
  }
}

/**
 * A reload's refusal as a red: none, or WebKit's `StoreHeldError` while the ended page's worker
 * still held the store's files, which the page's next call opens again (`bench/reload.ts`).
 */
function refused(what: string, refusal: string | undefined): string[] {
  if (refusal === undefined || refusal.startsWith("EMBEDDED_STORAGE ConvexEmbeddedStoreHeldError"))
    return [];
  return [`${what} was refused: ${refusal}`];
}

/** How the page's list `shown` parts from the deployment's `hosted` ({@link Paginated}). */
function listed(shown: readonly string[], hosted: readonly string[]): string[] {
  const failures: string[] = [];
  const held = new Set(hosted);
  const seen = new Set<string>();
  let twice = 0;
  for (const id of shown) {
    if (seen.has(id)) twice += 1;
    else seen.add(id);
  }
  const foreign = [...seen].filter((id) => !held.has(id)).length;
  const missed = hosted.filter((id) => !seen.has(id)).length;
  if (twice > 0 || foreign > 0 || missed > 0)
    failures.push(
      `the page's list shows ${shown.length} rows for the deployment's ${hosted.length} documents: ${twice} twice, ${foreign} the deployment does not hold, ${missed} missed`,
    );
  else {
    const apart = shown.findIndex((id, at) => id !== hosted[at]);
    if (apart >= 0)
      failures.push(
        `the page's list parts from the deployment's order at row ${apart}: ${shown[apart]}, the deployment's ${hosted[apart]}`,
      );
  }
  return failures;
}

/** The documents a `documents:read` answer holds. */
function rows(answer: unknown): Summary[] {
  return Array.isArray(answer) ? answer.flatMap((row) => summary(row) ?? []) : [];
}

/** The documents of a page `documents:list` or `documents:search` answers. */
function pageOf(answer: unknown): Summary[] {
  return rows(Object(answer).page);
}

function summary(row: unknown): Summary | undefined {
  const { _id, slug, title, updatedAt } = Object(row);
  return typeof _id === "string" &&
    typeof slug === "string" &&
    typeof title === "string" &&
    typeof updatedAt === "number"
    ? { _id, slug, title, updatedAt }
    : undefined;
}

function likesOf(answer: unknown): number | undefined {
  const { likes } = Object(answer);
  return typeof likes === "number" ? likes : undefined;
}
