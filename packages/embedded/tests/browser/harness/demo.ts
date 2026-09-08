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

import { chromium } from "playwright";
import type { Browser, BrowserContext, Page } from "playwright";

import { hostedRemoteUrl } from "../../bench/harness/paths.js";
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

/** One terminal settlement as the demo's own client reported it. */
export interface DemoSettlement {
  code?: string;
  functionName: string;
  outcome: "applied" | "conflict" | "rejected";
  retainedRevisions?: Array<{ id: string; revId: string; table: string }>;
}

/** Everything one page load observed through public client channels. */
export interface DemoProbe {
  /** Distinct client instances this page load opened; a second one is a duplicate runtime boot. */
  clients: number;
  errors: string[];
  local: string[];
  replication: string[];
  settlements: DemoSettlement[];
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

/** The deployment's own view of one structural document field. */
export interface DemoBodyField {
  digest: string;
  empty: boolean;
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

/**
 * The window the harness resolves a freshly created document through.
 *
 * `documents` declares two CRDT fields and a replicated query materializes every declared field of
 * every row its handler read, so the component's `MAX_MATERIALIZE_FIELDS` refuses this read above 64
 * rows however high `documents:read` lets `limit` go. The refusal arrives as a whole-query
 * `Server Error`, not as a truncated list, so a limit above the ceiling is not a bigger window — it
 * is no window at all once the shared deployment grows past it. 40 is what the demo page itself
 * watches, so a row the harness cannot resolve here is a row the page's own sidebar does not hold
 * either; and the lane only ever resolves a document it has just created, whose create and whose
 * every title splice stamp the `updatedAt` this window orders by.
 */
const DEMO_LIST_LIMIT = 40;

/** The workspace deployment the demo already points at, read over plain HTTP. */
export class DemoDeployment {
  constructor(private readonly url: string) {}

  async getBody(id: string): Promise<DemoBodyField> {
    return await this.call<DemoBodyField>("query", "documents:body", { id });
  }

  async getDocument(id: string): Promise<DemoDocument | null> {
    const rows = await this.call<DemoDocument[]>("query", "documents:read", { id });
    return rows[0] ?? null;
  }

  async listDocuments(): Promise<DemoDocument[]> {
    return await this.call<DemoDocument[]>("query", "documents:read", { limit: DEMO_LIST_LIMIT });
  }

  /**
   * Revisions the deployment archived for one document. Every origin here is a user edit that was
   * displaced rather than applied, so a non-empty list is the durable shape of data loss.
   */
  async listRetainedRevs(id: string): Promise<Array<{ origin: string; revId: string }>> {
    const result = await this.call<{ page: Array<{ origin: string; revId: string }> }>(
      "query",
      "rev:list",
      { where: { id, status: "retained" }, paginationOpts: { cursor: null, numItems: 64 } },
    );
    return result.page;
  }

  async removeDocument(id: string): Promise<void> {
    await this.call("mutation", "documents:del", { id });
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
  const url = hostedRemoteUrl;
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
      `The browser demo is not built at ${demoDistDir}. Run \`vp run build:browser:vite\` first.`,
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
    url: `http://127.0.0.1:${address.port}`,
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

export async function startDemoBrowser(): Promise<Browser> {
  return await chromium.launch({ headless: true });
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
    };
    (globalThis as unknown as { __demoProbe: unknown }).__demoProbe = probe;
    const seen = new Set<unknown>();
    const attach = (): void => {
      const client = (
        globalThis as unknown as {
          __convexEmbeddedDemoClient?: {
            connectionState(): {
              local: { error?: { message: string }; status: string };
              replication: { error?: { message: string }; status: string };
            };
            subscribeToConnectionState(callback: (state: unknown) => void): () => void;
            subscribeToMutationSettlements(callback: (settlement: unknown) => void): () => void;
          };
        }
      ).__convexEmbeddedDemoClient;
      if (!client || seen.has(client)) return;
      seen.add(client);
      probe.clients += 1;
      client.subscribeToMutationSettlements((settlement) => probe.settlements.push(settlement));
      client.subscribeToConnectionState(() => {
        const state = client.connectionState();
        if (probe.local.at(-1) !== state.local.status) probe.local.push(state.local.status);
        if (probe.replication.at(-1) !== state.replication.status) {
          probe.replication.push(state.replication.status);
        }
        const failure = state.local.error?.message ?? state.replication.error?.message;
        if (failure !== undefined && !probe.errors.includes(failure)) probe.errors.push(failure);
      });
    };
    setInterval(attach, 10);
  });
  page.on("pageerror", (error) => {
    pageFailures(page).push(`pageerror: ${error.message}`);
  });
  await page.goto(host.url);
  await waitForDemoReady(page);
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
          __convexEmbeddedDemoClient?: { connectionState(): { local: { status: string } } };
        }
      ).__convexEmbeddedDemoClient?.connectionState().local.status === "ready",
    null,
    { timeout: 90_000 },
  );
}

export async function readDemoProbe(page: Page): Promise<DemoProbe> {
  return await page.evaluate(
    () => (globalThis as unknown as { __demoProbe: DemoProbe }).__demoProbe,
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
  await page.locator('button[aria-label="Create document"]').click();
  const input = page.locator('input[aria-label="Document title"]');
  await input.waitFor({ state: "visible" });
  await page.waitForFunction(
    () =>
      (document.querySelector('input[aria-label="Document title"]') as HTMLInputElement | null)
        ?.disabled === false,
    null,
    { timeout: 30_000 },
  );
  await writeDemoTitle(page, title);
  const found = await pollFor(
    async () => (await deployment.listDocuments()).find((row) => row.title === title) ?? null,
    (row) => row !== null,
    60_000,
  );
  if (found === null) {
    throw new Error(`The deployment never stored a document titled ${JSON.stringify(title)}.`);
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

/** Type into the BlockNote body, which is bound to `documents.body` through the document handle. */
export async function writeDemoBody(page: Page, text: string): Promise<void> {
  const editor = page.locator(".ProseMirror").first();
  await editor.waitFor({ state: "visible" });
  await editor.click();
  await collapseToEnd(page);
  await page.keyboard.type(text, { delay: 12 });
}

/**
 * The body as the local CRDT holds it, flattened to text.
 *
 * This reads the Loro document the demo publishes for exactly this purpose rather than the rendered
 * ProseMirror view: the question every body test asks is whether the durable state carries the
 * characters, not whether they were painted.
 */
export async function readDemoBodyText(page: Page): Promise<string> {
  const snapshot = await page.evaluate(() =>
    (globalThis as unknown as { __demoBody?: { toJSON(): unknown } }).__demoBody?.toJSON(),
  );
  if (snapshot === undefined) throw new Error("The demo page exposes no open Loro body document.");
  const parts: string[] = [];
  // Only `children` carries authored text; every other key holds node names and block attributes.
  const walk = (node: unknown): void => {
    if (Array.isArray(node)) {
      for (const child of node) walk(child);
      return;
    }
    if (typeof node !== "object" || node === null) return;
    const children = (node as { children?: unknown }).children;
    if (Array.isArray(children)) {
      for (const child of children) {
        if (typeof child === "string") parts.push(child);
        else walk(child);
      }
      return;
    }
    for (const value of Object.values(node as Record<string, unknown>)) walk(value);
  };
  walk(snapshot);
  return parts.join("");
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
  timeoutMs = 45_000,
): Promise<string> {
  const settled = await pollFor(
    async () => (await deployment.getDocument(id))?.title ?? null,
    (title) => title === expected,
    timeoutMs,
  );
  return settled ?? "<document missing>";
}

/** Wait for the deployment to hold a non-empty structural body, returning its change marker. */
export async function waitForDurableBody(
  deployment: DemoDeployment,
  id: string,
  timeoutMs = 45_000,
): Promise<DemoBodyField> {
  return await pollFor(
    () => deployment.getBody(id),
    (field) => !field.empty,
    timeoutMs,
  );
}

/** Wait until the page's local body text contains `expected`, returning whatever it ended with. */
export async function waitForBodyText(
  page: Page,
  expected: string,
  timeoutMs = 45_000,
): Promise<string> {
  return await pollFor(
    () => readDemoBodyText(page).catch(() => ""),
    (text) => text.includes(expected),
    timeoutMs,
  );
}

/** Wait until the page has observed `count` settlements of `functionName`. */
export async function waitForSettlements(
  page: Page,
  functionName: string,
  count: number,
  timeoutMs = 45_000,
): Promise<DemoSettlement[]> {
  return await pollFor(
    async () =>
      (await readDemoProbe(page)).settlements.filter(
        (settlement) => settlement.functionName === functionName,
      ),
    (settlements) => settlements.length >= count,
    timeoutMs,
  );
}

/** Put the caret after everything already written; macOS never moves it with `End`. */
async function collapseToEnd(page: Page): Promise<void> {
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("ArrowRight");
}

async function pollFor<T>(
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
