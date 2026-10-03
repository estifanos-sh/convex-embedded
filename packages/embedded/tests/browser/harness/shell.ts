import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { chromium, webkit, type BrowserContext, type Page } from "playwright";
import { build, preview } from "vite";

import { convexEmbedded } from "../../../src/bundler/vite.js";
import { browserAliases, browserConvexDir } from "../../config/paths.js";
import { poll, within } from "../../testkit/browser/context.js";
import { Partition } from "../../testkit/partition.js";
import schema from "../../fixture/convex/schema.js";

const appRoot = fileURLToPath(new URL("../shell/", import.meta.url));
const read = makeFunctionReference<
  "query",
  { limit: number; prefix: string },
  Array<{ title: string }>
>("documents:read");

/** What the cold-start law observed, for the test to judge. */
export interface ColdStart {
  /** Titles the device read online, after its first load. */
  online: string[];
  /** Titles the device read after a cold start with no network and no server. */
  cold: string[];
  /** Titles the deployment holds once the device reconnected; empty without one. */
  synced: string[];
}

const ISOLATION = {
  "Cross-Origin-Embedder-Policy": "require-corp",
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Resource-Policy": "same-origin",
};

/** Loads the app and waits for its client to open; a client that fails to open fails here. */
async function ready(page: Page, url: string, label: string): Promise<void> {
  await page.goto(url);
  await page.waitForFunction(
    () => globalThis.__shell !== undefined || globalThis.__shellFailure !== undefined,
    undefined,
    { timeout: 60_000 },
  );
  const failure = await page.evaluate(() => globalThis.__shellFailure);
  if (failure !== undefined)
    throw new Error(`The ${label} load's client failed to open: ${failure}`);
}

async function connection(page: Page): Promise<string> {
  return await page.evaluate(() => globalThis.__shell?.connection() ?? "the app is not open");
}

async function titles(page: Page, prefix: string): Promise<string[]> {
  return await page.evaluate(async (scope) => {
    const shell = globalThis.__shell;
    if (shell === undefined) throw new Error("the app is not open");
    return await shell.read(scope);
  }, prefix);
}

async function write(page: Page, title: string): Promise<void> {
  await page.evaluate(async (value) => {
    const shell = globalThis.__shell;
    if (shell === undefined) throw new Error("the app is not open");
    await shell.write(value);
  }, title);
}

/**
 * Builds the shell app through the plugin, serves it, and loads it once online in a browser of
 * its own (a persistent profile, so its storage, service worker and caches outlive the process).
 * Then it stops the server, partitions the deployment off, quits the browser, and starts it
 * again: the app must load from the shell alone and read what the device holds. Healed, the
 * partition carries a write made offline to the deployment.
 *
 * Chromium also starts with Playwright's offline emulation. WebKit does not: under it, a
 * navigation its service worker answers fails as "WebKit encountered an internal error" even
 * with the response in hand, while the same cold start with the network refused (the server
 * down, the deployment partitioned) loads.
 */
export const shellCommands = {
  embeddedShellColdStart: async (
    _context: unknown,
    engine: string,
    remoteUrl: string | null,
    runId: string,
  ): Promise<ColdStart> => {
    const scratch = await mkdtemp(path.join(tmpdir(), "embedded-shell-"));
    const outDir = path.join(scratch, "dist");
    const profile = path.join(scratch, "profile");
    const launcher = engine === "webkit" ? webkit : chromium;
    const emulated = engine !== "webkit";
    const partition = remoteUrl === null ? undefined : await Partition.open(remoteUrl);
    const config = {
      configFile: false as const,
      define: { __SHELL_REMOTE_URL__: JSON.stringify(partition?.url ?? null) },
      logLevel: "warn" as const,
      plugins: [convexEmbedded({ convexDir: browserConvexDir, schema })],
      resolve: { alias: browserAliases },
      root: appRoot,
    };
    let context: BrowserContext | undefined;
    try {
      await build({ ...config, build: { emptyOutDir: true, outDir } });
      const server = await preview({
        ...config,
        build: { outDir },
        preview: { headers: ISOLATION, host: "127.0.0.1", port: 0 },
      });
      const url = server.resolvedUrls?.local[0];
      if (url === undefined) throw new Error("the preview server names no URL");

      context = await launcher.launchPersistentContext(profile, { headless: true });
      const first = context.pages()[0] ?? (await context.newPage());
      await ready(first, url, "first");
      await write(first, `${runId}:online`);
      const online = await titles(first, runId);
      await within(
        first.evaluate(async () => {
          await navigator.serviceWorker.ready;
          while (navigator.serviceWorker.controller === null) {
            await new Promise((resolve) => setTimeout(resolve, 50));
          }
        }),
        "the shell's service worker to control the page",
      );
      const hosted = remoteUrl === null ? undefined : new ConvexHttpClient(remoteUrl);
      const held = async () =>
        (await hosted?.query(read, { limit: 100, prefix: runId }))?.map((row) => row.title) ?? [];
      if (hosted !== undefined) {
        await poll(
          async () => (await held()).includes(`${runId}:online`) || undefined,
          "the online write to reach the deployment",
          async () => await connection(first),
        );
      }

      await server.close();
      partition?.down();
      for (const page of context.pages()) await page.close();
      await context.close();

      context = await launcher.launchPersistentContext(profile, {
        headless: true,
        offline: emulated,
      });
      const cold = context.pages()[0] ?? (await context.newPage());
      await ready(cold, url, "cold");
      await write(cold, `${runId}:offline`);
      const coldTitles = await titles(cold, runId);

      if (emulated) await context.setOffline(false);
      partition?.up();
      const synced =
        hosted === undefined
          ? []
          : await poll(
              async () => {
                const titles = await held();
                return titles.includes(`${runId}:offline`) ? titles : undefined;
              },
              "the offline write to reach the deployment once reconnected",
              async () => await connection(cold),
            );
      return { cold: coldTitles, online, synced };
    } finally {
      await context?.close().catch(() => undefined);
      await partition?.close();
      await rm(scratch, { force: true, recursive: true });
    }
  },
};
