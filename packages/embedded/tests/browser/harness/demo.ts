/**
 * Drives the built browser demo against the workspace's real Convex deployment.
 *
 * @remarks
 * Nothing here reaches into demo internals it does not have to: the page is the production bundle
 * served over HTTP, every edit goes through the same keyboard events a person produces, and every
 * assertion reads either the durable deployment or the client's own public settlement channel.
 * Cross-origin isolation is a load-bearing header, not a nicety — `ConvexEmbeddedClient` refuses to
 * open browser storage without `SharedArrayBuffer`, so the host must send COOP/COEP or every test
 * degrades into asserting against a client that never started.
 *
 * @internal
 */
import { appendFileSync } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, normalize, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { chromium, webkit } from "playwright";
import type { Browser, BrowserContext, Page } from "playwright";

import { hostedRemoteUrl } from "../../config/environment.js";
import { getTimerTime } from "../../../src/lib/time.js";

const repoRootUrl = new URL("../../../../../", import.meta.url);
const demoDistDir = fileURLToPath(new URL("demos/browser/vite/dist/", repoRootUrl));

const contentTypes: Record<string, string> = {
  ".css": "text/css",
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".json": "application/json",
  ".map": "application/json",
  ".mjs": "text/javascript",
  ".png": "image/png",
  ".svg": "image/svg+xml",
  ".txt": "text/plain; charset=utf-8",
  ".wasm": "application/wasm",
  ".woff2": "font/woff2",
};

/** One terminal settlement as the demo's own client traced it on a `remote.tick` span. */
export interface DemoSettlement {
  /** The deployment's message for a settlement that was not applied. */
  cause?: string;
  code?: string;
  functionName: string;
  /** Milliseconds between dispatching the push and observing its verdict. */
  hostedMs?: number;
  mutationId?: string;
  outcome: "applied" | "rejected";
  /** The admission law a field refused an `EMBEDDED_INADMISSIBLE` group under. */
  refusal?: string;
}

/** One mutation the page's client ran, as its `client.mutation` span closed. */
export interface DemoCommit {
  functionName: string;
  /** Where it ran: `local` (committed on the device) or `hosted`. */
  route?: string;
  start: number;
  end: number;
  error?: string;
  /** The arguments, as the client traced them while observed: a body save's blocks. */
  args?: string;
}

/** The pending queue a `remote.tick` reported when it closed. */
export interface DemoTick {
  end: number;
  inflight?: number;
  mutations?: number;
  settlements?: number;
  pushed?: number;
  pushError?: string;
}

/** Everything one page load observed through public client channels. */
export interface DemoProbe {
  /** Distinct client instances this page load opened; a second one is a duplicate runtime boot. */
  clients: number;
  errors: string[];
  local: string[];
  replication: string[];
  settlements: DemoSettlement[];
  commits: DemoCommit[];
  /** The last few ticks, newest last. */
  ticks: DemoTick[];
  /** Each replication sync state the page's connection moved to, with when it did. */
  syncs: Array<{ at: number; sync: string }>;
}

/**
 * What a page holds when a test fails: its probe, its editor's body, the identity its client
 * negotiated, and each replicated mutation of this page load that has no settlement yet.
 */
export interface DemoState {
  body: string;
  sync: string | null;
  identity: unknown;
  connection: unknown;
  /** This page load's replicated mutation ids the deployment has not settled. */
  unsettled: string[];
  lastCommit: DemoCommit | null;
  lastSettlement: DemoSettlement | null;
  lastTick: DemoTick | null;
  probe: DemoProbe;
}

/** A static host for the built demo, bound to an ephemeral port so it never collides with 5173. */
export interface DemoHost {
  close(): Promise<void>;
  url: string;
}

/** A durable document summary as the deployment stores it. */
export interface DemoDocument {
  _id: string;
  slug: string;
  title: string;
  updatedAt: number;
}

/** One line of the lane's durability witness. */
export interface DemoWitnessRecord {
  at: number;
  kind: "created" | "probe" | "retained";
  test: string;
  [field: string]: unknown;
}

/**
 * Append one witness line.
 *
 * @remarks
 * This lane cannot read the devtools diagnostic stream: `startEmbeddedDevtoolsSink` forwards it to
 * a Vite dev server, the demo loads devtools only under `import.meta.env.DEV`, and this lane serves
 * a production build over plain HTTP by construction. What it can read are the client's own public
 * settlement and connection channels plus the deployment's revision index, so those are what the
 * witness records — enough to decide the three durability questions the lane exists to ask, and
 * honestly short of the per-operation `args.id` stream the dev-server log carries.
 */
export function recordDemoWitness(file: string, record: DemoWitnessRecord): void {
  appendFileSync(file, `${JSON.stringify(record)}\n`);
}

/** Match the sidebar window when resolving freshly created documents. */
const DEMO_LIST_LIMIT = 8;

/** The workspace deployment the demo already points at, read over plain HTTP. */
export class DemoDeployment {
  constructor(private readonly url: string) {}

  async getDocument(id: string): Promise<DemoDocument | null> {
    const rows = await this.call<DemoDocument[]>("query", "documents:read", { id });
    return rows[0] ?? null;
  }

  async listDocuments(): Promise<DemoDocument[]> {
    return await this.call<DemoDocument[]>("query", "documents:read", { limit: DEMO_LIST_LIMIT });
  }

  /**
   * Revisions the deployment archived for one document: a write it refused, or (`displaced`) the
   * row a restore overwrote, kept so the restore can be undone.
   */
  async listRetainedRevs(id: string): Promise<Array<{ origin: string; revId: string }>> {
    const result = await this.call<{
      page: Array<{ origin: string; revId: string; status: "active" | "retained" }>;
    }>("query", "rev:list", { where: { id }, paginationOpts: { cursor: null, numItems: 64 } });
    return result.page.filter((revision) => revision.status === "retained");
  }

  /** Every document, newest first, read a page at a time as the demo's list reads them. */
  async allDocuments(): Promise<DemoDocument[]> {
    const documents: DemoDocument[] = [];
    let cursor: string | null = null;
    for (;;) {
      const page: { page: DemoDocument[]; isDone: boolean; continueCursor: string } =
        await this.call("query", "documents:list", { paginationOpts: { cursor, numItems: 64 } });
      documents.push(...page.page);
      if (page.isDone) return documents;
      cursor = page.continueCursor;
    }
  }

  /** The titles of the documents the deployment's own search index finds for `query`, in order. */
  async searchTitles(query: string): Promise<string[]> {
    const page: { page: DemoDocument[] } = await this.call("query", "documents:search", {
      query,
      paginationOpts: { cursor: null, numItems: 64 },
    });
    return page.page.map((document) => document.title);
  }

  async removeDocument(id: string): Promise<void> {
    await this.call("mutation", "documents:del", { id });
  }

  async createRev(id: string): Promise<{ revId: string }> {
    // A document's savepoint spans its blocks, whose rows hold the body's text.
    return await this.call<{ revId: string }>("mutation", "rev:create", {
      id,
    });
  }

  /** The text of each block row the deployment holds for one document. */
  async blockTexts(id: string): Promise<string[]> {
    const result = await this.call<{ page: Array<{ content: { text: string } }> }>(
      "query",
      "documents:blocks",
      { id, paginationOpts: { cursor: null, numItems: 64 } },
    );
    return result.page.map((block) => block.content.text);
  }

  async restoreRev(id: string, revId: string): Promise<void> {
    await this.call("mutation", "rev:restore", { id, revId });
  }

  /** A document's likes and tags, as the deployment holds them. */
  async getMeta(id: string): Promise<{ likes: number; tags: string[] }> {
    return await this.call("query", "meta:get", { id });
  }

  /** A document's review status and reviewer, as the deployment holds them. */
  async getReview(id: string): Promise<{ status: string; reviewer: string | null } | null> {
    return await this.call("query", "review:get", { id });
  }

  /** Changes a document's status with no signed-in identity, which the deployment refuses. */
  async updateReviewUnauthenticated(id: string, status: string): Promise<void> {
    await this.call("mutation", "review:update", { id, status });
  }

  private async call<T>(kind: "mutation" | "query", path: string, args: unknown): Promise<T> {
    const response = await fetch(`${this.url}/api/${kind}`, {
      body: JSON.stringify({ args, format: "convex_encoded_json", path }),
      headers: { "content-type": "application/json" },
      method: "POST",
    });
    const payload = (await response.json()) as
      | { status: "success"; value: T }
      | { errorMessage: string; status: "error" };
    if (payload.status !== "success") {
      throw new Error(`${path} failed on ${this.url}: ${payload.errorMessage}`);
    }
    return payload.value;
  }
}

/** The deployment the demo build was compiled against, or a failure naming the missing setting. */
export function requireDemoDeployment(): DemoDeployment {
  const url = hostedRemoteUrl();
  if (!url) {
    throw new Error(
      "Set VITE_CONVEX_URL in the repository root .env.local before running the demo lane.",
    );
  }
  return new DemoDeployment(url);
}

/** Serve the built demo with the cross-origin isolation its storage layer requires. */
export async function startDemoHost(): Promise<DemoHost> {
  try {
    await stat(join(demoDistDir, "index.html"));
  } catch {
    throw new Error(
      `The browser demo is not built at ${demoDistDir}. Run \`uv run tool demo build\` first.`,
    );
  }
  const server = createServer((request, response) => {
    void serve(request.url ?? "/", response);
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("Demo host has no port.");
  return {
    close: () =>
      new Promise<void>((done, fail) => {
        server.closeAllConnections();
        server.close((error) => (error ? fail(error) : done()));
      }),
    url: process.env.DEMO_HOST_URL ?? `http://127.0.0.1:${address.port}`,
  };
}

async function serve(
  requestUrl: string,
  response: import("node:http").ServerResponse,
): Promise<void> {
  const pathname = new URL(requestUrl, "http://127.0.0.1").pathname;
  let file = resolve(join(demoDistDir, normalize(decodeURIComponent(pathname))));
  if (relative(demoDistDir, file).startsWith("..")) file = join(demoDistDir, "index.html");
  try {
    if ((await stat(file)).isDirectory()) file = join(file, "index.html");
  } catch {
    file = join(demoDistDir, "index.html");
  }
  try {
    const body = await readFile(file);
    response.writeHead(200, {
      "content-type": contentTypes[extname(file)] ?? "application/octet-stream",
      "cross-origin-embedder-policy": "require-corp",
      "cross-origin-opener-policy": "same-origin",
      "cross-origin-resource-policy": "same-origin",
    });
    response.end(body);
  } catch (error) {
    response.writeHead(404, { "content-type": "text/plain" });
    response.end(String(error));
  }
}

export async function startDemoBrowser(
  engine: "chromium" | "webkit" = "chromium",
): Promise<Browser> {
  return await (engine === "webkit" ? webkit : chromium).launch({ headless: true });
}

/**
 * Attach the observation probe before any demo module evaluates.
 *
 * The demo memoizes its client on `globalThis`, so latching onto that slot from an init script
 * catches the very first client of every page load — including one a reload replaces — and counting
 * distinct instances is how a second runtime boot in one page load becomes visible at all.
 */
export async function openDemoPage(context: BrowserContext, host: DemoHost): Promise<Page> {
  const page = await context.newPage();
  await page.addInitScript(() => {
    const probe = {
      clients: 0,
      errors: [] as string[],
      local: [] as string[],
      replication: [] as string[],
      settlements: [] as unknown[],
      commits: [] as unknown[],
      ticks: [] as unknown[],
      syncs: [] as Array<{ at: number; sync: string }>,
    };
    (globalThis as unknown as { __demoProbe: unknown }).__demoProbe = probe;
    (globalThis as unknown as { __demoBodyTrace: unknown[] }).__demoBodyTrace = [];
    const seen = new Set<unknown>();
    const attach = (): void => {
      const client = (
        globalThis as unknown as {
          __convexEmbeddedDemoClient?: {
            connection: {
              get(): {
                local: { error?: { message: string }; status: string };
                replication: { error?: { message: string }; status: string };
              };
              subscribe(callback: (state: unknown) => void): () => void;
            };
            trace: {
              subscribe(
                callback: (span: {
                  attributes?: Record<string, unknown>;
                  end?: number;
                  error?: string;
                  events: Array<{ attributes?: Record<string, unknown>; name: string }>;
                  name: string;
                  start: number;
                }) => void,
              ): () => void;
            };
          };
        }
      ).__convexEmbeddedDemoClient;
      if (!client || seen.has(client)) return;
      seen.add(client);
      probe.clients += 1;
      client.trace.subscribe((span) => {
        if (span.end === undefined) return;
        if (span.name === "client.mutation") {
          probe.commits.push({
            functionName: span.attributes?.function,
            route: span.attributes?.route,
            args: span.attributes?.args,
            start: span.start,
            end: span.end,
            error: span.error,
          });
          return;
        }
        if (span.name !== "remote.tick") return;
        const attributes = span.attributes ?? {};
        probe.ticks.push({
          end: span.end,
          inflight: attributes["queued.inflight"],
          mutations: attributes["queued.mutations"],
          settlements: attributes["queued.settlements"],
          pushed: attributes.pushed,
          pushError: attributes["push.error"],
        });
        if (probe.ticks.length > 8) probe.ticks.shift();
        for (const event of span.events) {
          if (event.name !== "settled") continue;
          const attributes = event.attributes ?? {};
          probe.settlements.push({
            cause: attributes.cause,
            code: attributes.code,
            functionName: attributes.function,
            hostedMs: attributes.hosted_ms,
            mutationId: attributes.mutation,
            outcome: attributes.outcome,
            refusal: attributes.refusal,
          });
        }
      });
      const observeConnection = (): void => {
        const state = client.connection.get();
        if (probe.local.at(-1) !== state.local.status) probe.local.push(state.local.status);
        if (probe.replication.at(-1) !== state.replication.status) {
          probe.replication.push(state.replication.status);
        }
        const sync =
          "sync" in state.replication && typeof state.replication.sync === "string"
            ? state.replication.sync
            : state.replication.status;
        if (probe.syncs.at(-1)?.sync !== sync) probe.syncs.push({ at: Date.now(), sync });
        const failure = state.local.error?.message ?? state.replication.error?.message;
        if (failure !== undefined && !probe.errors.includes(failure)) probe.errors.push(failure);
      };
      client.connection.subscribe(observeConnection);
      observeConnection();
    };
    setInterval(attach, 10);
  });
  page.on("pageerror", (error) => {
    pageFailures(page).push(`pageerror: ${error.message}`);
  });
  await page.goto(host.url);
  await waitForDemoReady(page);
  // Under `DEMO_HOST_URL` the lane drives a running dev server instead of its own production
  // build, and opening the devtools panel starts the sink that records every tick to the dev
  // server's log — the per-turn view this lane otherwise cannot see.
  if (process.env.DEMO_HOST_URL !== undefined) {
    await page.getByRole("button", { name: "Open TanStack Devtools" }).click();
    await page.waitForTimeout(500);
  }
  return page;
}

const failuresByPage = new WeakMap<Page, string[]>();

/** Uncaught page failures observed since this page was opened. */
export function pageFailures(page: Page): string[] {
  const existing = failuresByPage.get(page);
  if (existing) return existing;
  const created: string[] = [];
  failuresByPage.set(page, created);
  return created;
}

export async function waitForDemoReady(page: Page): Promise<void> {
  await page.waitForFunction(
    () =>
      (
        globalThis as unknown as {
          __convexEmbeddedDemoClient?: { connection: { get(): { local: { status: string } } } };
        }
      ).__convexEmbeddedDemoClient?.connection.get().local.status === "ready",
    null,
    { timeout: 90_000 },
  );
}

export async function readDemoProbe(page: Page): Promise<DemoProbe> {
  return await page.evaluate(
    () => (globalThis as unknown as { __demoProbe: DemoProbe }).__demoProbe,
  );
}

async function readDemoConnectionState(page: Page): Promise<unknown> {
  return await page.evaluate(
    () =>
      (
        globalThis as unknown as {
          __convexEmbeddedDemoClient?: { connection: { get(): unknown } };
        }
      ).__convexEmbeddedDemoClient?.connection.get() ?? null,
  );
}

/**
 * Create a document through the demo's own button and give it a title unique to this run.
 *
 * The demo has no routing, so a run-unique title is also the only handle a later page load has for
 * re-selecting the same row out of the sidebar.
 */
export async function createDemoDocument(
  page: Page,
  deployment: DemoDeployment,
  title: string,
): Promise<string> {
  // A page that already shows a document has its title input enabled before the click; typing
  // into it then renames that document. The new one is selected once the input reads its title
  // and the list holds one more untitled row than before.
  const before = await page.locator('button.documentRowSelect[title="Untitled"]').count();
  await page.locator('button[aria-label="Create document"]').click();
  const input = page.locator('input[aria-label="Document title"]');
  await input.waitFor({ state: "visible" });
  await page.waitForFunction(
    (previous) => {
      const field = document.querySelector('input[aria-label="Document title"]');
      const untitled = document.querySelectorAll(
        'button.documentRowSelect[title="Untitled"]',
      ).length;
      const active = document.querySelector(".documentRow.active button.documentRowSelect");
      return (
        field instanceof HTMLInputElement &&
        !field.disabled &&
        field.value === "Untitled" &&
        untitled > previous &&
        active?.getAttribute("title") === "Untitled"
      );
    },
    before,
    { timeout: 30_000 },
  );
  await writeDemoTitle(page, title);
  const found = await pollFor(
    async () => (await deployment.listDocuments()).find((row) => row.title === title) ?? null,
    (row) => row !== null,
    60_000,
  );
  if (found === null) {
    const [probe, state, draft] = await Promise.all([
      readDemoProbe(page),
      readDemoConnectionState(page),
      input.inputValue(),
    ]);
    throw new Error(
      `The deployment never stored a document titled ${JSON.stringify(title)}: ${JSON.stringify({
        draft,
        failures: pageFailures(page),
        probe,
        state,
      })}`,
    );
  }
  return found._id;
}

/** Replace the title one keystroke at a time, the way a person retitles a document. */
export async function writeDemoTitle(page: Page, title: string): Promise<void> {
  const input = page.locator('input[aria-label="Document title"]');
  await input.click();
  await page.keyboard.press("ControlOrMeta+a");
  for (const character of title) {
    await page.keyboard.type(character);
    await page.waitForTimeout(30);
  }
}

/** Delete the title one backspace at a time, leaving the field empty. */
export async function clearDemoTitle(page: Page): Promise<void> {
  const input = page.locator('input[aria-label="Document title"]');
  await input.click();
  await collapseToEnd(page);
  const length = (await input.inputValue()).length;
  for (let index = 0; index < length; index += 1) {
    await page.keyboard.press("Backspace");
    await page.waitForTimeout(30);
  }
}

export async function readDemoTitleDraft(page: Page): Promise<string> {
  return await page.locator('input[aria-label="Document title"]').inputValue();
}

/**
 * Type `text` into the body and wait until the body's save of it has committed on the device: a
 * `documents.saveBody` that started after the last keystroke, which the body's pause starts.
 */
export async function writeDemoBody(page: Page, text: string): Promise<void> {
  const editor = page.locator(".bn-editor").first();
  await editor.waitFor({ state: "visible", timeout: 60_000 });
  await editor.click();
  await page.keyboard.type(text);
  const typed = await page.evaluate(() => Date.now());
  const saved = (commits: DemoCommit[]): DemoCommit | undefined =>
    commits.find((commit) => commit.functionName === "documents:saveBody" && commit.start >= typed);
  const commits = await pollFor(
    async () => (await readDemoProbe(page)).commits,
    (commits) => saved(commits) !== undefined,
    60_000,
  );
  const commit = saved(commits);
  if (commit === undefined || commit.error !== undefined) {
    throw new Error(
      `The body never saved ${JSON.stringify(text)}: ${JSON.stringify({
        commit,
        state: await readDemoState(page),
      })}`,
    );
  }
}

/** What `page` holds now; see {@link DemoState}. */
export async function readDemoState(page: Page): Promise<DemoState> {
  const probe = await readDemoProbe(page);
  const held = await page.evaluate(() => {
    const client = (
      globalThis as unknown as {
        __convexEmbeddedDemoClient?: {
          runnerId?: string;
          nextMutationId?: number;
          authState?: { identity?: unknown };
          connection: { get(): unknown };
        };
      }
    ).__convexEmbeddedDemoClient;
    return {
      runner: client?.runnerId ?? null,
      next: client?.nextMutationId ?? 1,
      identity: client?.authState?.identity ?? null,
      connection: client?.connection.get() ?? null,
    };
  });
  const settled = new Set(probe.settlements.map((settlement) => settlement.mutationId));
  const unsettled: string[] = [];
  if (held.runner !== null) {
    for (let ordinal = 1; ordinal < held.next; ordinal += 1) {
      const id = `${held.runner}:${ordinal}`;
      if (!settled.has(id)) unsettled.push(id);
    }
  }
  return {
    body: await readDemoBody(page).catch(() => ""),
    sync: await page
      .locator(".syncStatus")
      .getAttribute("aria-label")
      .catch(() => null),
    identity: held.identity,
    connection: held.connection,
    unsettled,
    lastCommit: probe.commits.at(-1) ?? null,
    lastSettlement: probe.settlements.at(-1) ?? null,
    lastTick: probe.ticks.at(-1) ?? null,
    probe,
  };
}

export async function readDemoBody(page: Page): Promise<string> {
  return await page.locator(".bn-editor").first().innerText();
}

/**
 * Whether `state` has nothing left to push. The tab whose worker leads the store traces the ticks
 * that push and settle: one that closed after the page's last mutation and reported an empty
 * queue answers for every tab of the store. A tab whose worker follows traces no tick, and a
 * settlement of its write is traced in the leading tab, so it waits for its connection to move to
 * `idle` after its last mutation instead.
 */
function synced(state: DemoState): boolean {
  const { lastCommit, lastTick } = state;
  if (state.sync !== "Synced") return false;
  if (lastCommit === null) return true;
  if (lastTick !== null && lastTick.end > lastCommit.end)
    return lastTick.mutations === 0 && lastTick.inflight === 0;
  return state.probe.syncs.some((sync) => sync.at >= lastCommit.end && sync.sync === "idle");
}

/**
 * Wait until the deployment has settled every replicated mutation this page load committed, and
 * the page reports itself synced. The label alone can read "Synced" before a write
 * just typed has queued, so the settlements are what this waits on.
 */
export async function waitForDemoSynced(page: Page): Promise<void> {
  const state = await pollFor(async () => await readDemoState(page), synced, 60_000);
  if (!synced(state)) {
    throw new Error(`The page never synced: ${JSON.stringify(state)}`);
  }
}

export async function waitForDemoBody(page: Page, expected: string): Promise<string> {
  return await pollFor(
    async () => await readDemoBody(page).catch(() => ""),
    (body) => body.includes(expected),
    60_000,
  );
}

export async function selectDemoDocument(page: Page, title: string): Promise<void> {
  const row = page.locator(`button.documentRowSelect[title=${JSON.stringify(title)}]`);
  await row.first().waitFor({ state: "visible", timeout: 60_000 });
  await row.first().click();
  await page.waitForFunction(
    (expected) =>
      (document.querySelector('input[aria-label="Document title"]') as HTMLInputElement | null)
        ?.value === expected,
    title,
    { timeout: 60_000 },
  );
}

/** Wait for the deployment itself to report `title`, and report what it settled on when it does not. */
export async function waitForDurableTitle(
  deployment: DemoDeployment,
  id: string,
  expected: string,
  timeoutMs = 20_000,
): Promise<string> {
  const settled = await pollFor(
    async () => (await deployment.getDocument(id))?.title ?? null,
    (title) => title === expected,
    timeoutMs,
  );
  return settled ?? "<document missing>";
}

/** Wait until the page has observed `count` settlements of `functionName`. */
export async function waitForSettlements(
  page: Page,
  functionName: string,
  count: number,
  timeoutMs = 20_000,
): Promise<DemoSettlement[]> {
  const settlements = await pollFor(
    async () =>
      (await readDemoProbe(page)).settlements.filter(
        (settlement) => settlement.functionName === functionName,
      ),
    (settlements) => settlements.length >= count,
    timeoutMs,
  );
  if (settlements.length < count) {
    const [body, probe, status] = await Promise.all([
      readDemoBody(page).catch(() => "<unavailable>"),
      readDemoProbe(page),
      page.locator(".syncStatus").getAttribute("aria-label"),
    ]);
    throw new Error(
      `Timed out waiting for ${count} ${functionName} settlement(s); observed ${settlements.length}: ${JSON.stringify({ body, probe, status })}`,
    );
  }
  return settlements;
}

/** Put the caret after everything already written; macOS never moves it with `End`. */
async function collapseToEnd(page: Page): Promise<void> {
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("ArrowRight");
}

export async function pollFor<T>(
  read: () => Promise<T>,
  done: (value: T) => boolean,
  timeoutMs: number,
): Promise<T> {
  const deadline = getTimerTime() + timeoutMs;
  let value = await read();
  while (!done(value) && getTimerTime() < deadline) {
    await new Promise((wake) => setTimeout(wake, 400));
    value = await read();
  }
  return value;
}
