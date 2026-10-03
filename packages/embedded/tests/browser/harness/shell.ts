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
import { Gate } from "./gate.js";
import { poll, within } from "../../testkit/browser/context.js";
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

async function ready(page: Page, url: string): Promise<void> {
  await page.goto(url);
  await page.waitForFunction(() => globalThis.__shell !== undefined, undefined, {
    timeout: 60_000,
  });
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
 * Then it stops the server, closes the gate to the deployment, quits the browser, and starts it
 * again: the app must load from the shell alone and read what the device holds. Reopened, the
 * gate carries a write made offline to the deployment.
 *
 * Chromium also starts with Playwright's offline emulation. WebKit does not: under it, a
 * navigation its service worker answers fails as "WebKit encountered an internal error" even
 * with the response in hand, while the same cold start with the network refused (the server
 * down, the gate closed) loads.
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
    const gate = remoteUrl === null ? undefined : await Gate.open(remoteUrl);
    const config = {
      configFile: false as const,
      define: { __SHELL_REMOTE_URL__: JSON.stringify(gate?.url ?? null) },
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
      await ready(first, url);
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
        );
      }

      await server.close();
      await gate?.close();
      for (const page of context.pages()) await page.close();
      await context.close();

      context = await launcher.launchPersistentContext(profile, {
        headless: true,
        offline: emulated,
      });
      const cold = context.pages()[0] ?? (await context.newPage());
      await ready(cold, url);
      await write(cold, `${runId}:offline`);
      const coldTitles = await titles(cold, runId);

      if (emulated) await context.setOffline(false);
      await gate?.reopen();
      const synced =
        hosted === undefined
          ? []
          : await poll(async () => {
              const titles = await held();
              return titles.includes(`${runId}:offline`) ? titles : undefined;
            }, "the offline write to reach the deployment once reconnected");
      return { cold: coldTitles, online, synced };
    } finally {
      await context?.close().catch(() => undefined);
      await gate?.close();
      await rm(scratch, { force: true, recursive: true });
    }
  },
};
