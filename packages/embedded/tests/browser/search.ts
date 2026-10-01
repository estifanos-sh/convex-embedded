/**
 * The browser demo searches its collaborative titles with `withSearchIndex` through a replicated
 * query, on the device and on the deployment alike. Titles are drawn from a vocabulary tagged with
 * the run, so only this run's documents match; each drawn query typed into the search box shows
 * exactly the titles the deployment's own search index finds. Offline, a drawn retitle is found
 * by its new words and no longer by its old ones; once it reconnects the two agree again.
 *
 * Only the match set is compared with the deployment. BM25 ranks over every row each side holds,
 * and here the deployment's table also holds every other demo test's documents, written in
 * parallel, which the device never pulls, so their order may legitimately part. Exact order
 * parity over a corpus both sides hold whole is certified by `tests/remote/search.ts`.
 */
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import type { Browser, BrowserContext, Page } from "playwright";

import {
  createDemoDocument,
  openDemoPage,
  pollFor,
  requireDemoDeployment,
  selectDemoDocument,
  startDemoBrowser,
  startDemoHost,
  waitForDemoSynced,
  writeDemoTitle,
  type DemoHost,
} from "./harness/demo.js";
import { settings } from "../testkit/merge/history.js";
import { read as readWallTime } from "../testkit/time.js";
import "../testkit/browser/globals.js";

const deployment = requireDemoDeployment();
const WORDS = ["river", "rivet", "stone", "field", "north", "amber"];
const createdIds: string[] = [];
const contexts: BrowserContext[] = [];

let browser: Browser;
let host: DemoHost;

beforeAll(async () => {
  host = await startDemoHost();
  browser = await startDemoBrowser();
}, 180_000);

afterAll(async () => {
  for (const context of contexts.splice(0)) await context.close().catch(() => undefined);
  await browser?.close();
  await host?.close();
  for (const id of createdIds.splice(0)) await deployment.removeDocument(id).catch(() => undefined);
}, 120_000);

/** The titles the demo's list shows, in order. */
async function shown(page: Page): Promise<string[]> {
  return await page
    .locator("button.documentRowSelect")
    .evaluateAll((rows) => rows.map((row) => row.getAttribute("title") ?? ""));
}

/** Types `query` into the search box and waits for the list to show `expected`, in order. */
async function searchFor(page: Page, query: string, expected: string[]): Promise<string[]> {
  await page.locator('input[aria-label="Search documents"]').fill(query);
  return await pollFor(
    async () => await shown(page),
    (titles) => JSON.stringify(titles) === JSON.stringify(expected),
    30_000,
  );
}

/** Types `query` into the search box and waits for the list to show `expected` in any order. */
async function matchesFor(page: Page, query: string, expected: string[]): Promise<string[]> {
  await page.locator('input[aria-label="Search documents"]').fill(query);
  const sorted = JSON.stringify(expected.toSorted());
  const titles = await pollFor(
    async () => await shown(page),
    (titles) => JSON.stringify(titles.toSorted()) === sorted,
    30_000,
  );
  return titles.toSorted();
}

function drawTitle(tc: hegel.TestCase, tag: string): string {
  const count = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
  return Array.from({ length: count }, () => `${tag}${tc.draw(gs.sampledFrom(WORDS))}`).join(" ");
}

function drawQuery(tc: hegel.TestCase, tag: string): string {
  const word = `${tag}${tc.draw(gs.sampledFrom(WORDS))}`;
  const keep = tc.draw(gs.integers({ minValue: tag.length + 1, maxValue: word.length }));
  return tc.draw(gs.booleans())
    ? word.slice(0, keep)
    : `${tag}${tc.draw(gs.sampledFrom(WORDS))} ${word.slice(0, keep)}`;
}

describe("browser demo search", () => {
  test("finds the collaborative titles the deployment finds, offline and online", async () => {
    let run = 0;
    await hegel.testAsync(async (tc) => {
      run += 1;
      const tag = `s${readWallTime().toString(36)}r${run}`;
      const context = await browser.newContext();
      contexts.push(context);
      const page = await openDemoPage(context, host);
      const titles = Array.from(
        { length: tc.draw(gs.integers({ minValue: 2, maxValue: 4 })) },
        () => drawTitle(tc, tag),
      );
      const unique = titles.map((title, at) => `${title} ${tag}n${at}`);
      for (const title of unique)
        createdIds.push(await createDemoDocument(page, deployment, title));
      await waitForDemoSynced(page);
      for (let at = tc.draw(gs.integers({ minValue: 1, maxValue: 3 })); at > 0; at -= 1) {
        const query = drawQuery(tc, tag);
        const expected = (await deployment.searchTitles(query)).toSorted();
        expect(await matchesFor(page, query, expected), query).toEqual(expected);
      }

      // Offline, a retitle is searchable by its new words at once and no longer by its old.
      const target = tc.draw(gs.integers({ minValue: 0, maxValue: unique.length - 1 }));
      const before = unique[target] ?? "";
      const after = `${drawTitle(tc, tag)} ${tag}m${target}`;
      await page.locator('input[aria-label="Search documents"]').fill("");
      await selectDemoDocument(page, before);
      await context.setOffline(true);
      await writeDemoTitle(page, after);
      await searchFor(page, `${tag}m${target}`, [after]);
      await searchFor(page, `${tag}n${target}`, []);
      await context.setOffline(false);
      await page.locator('input[aria-label="Search documents"]').fill("");
      await waitForDemoSynced(page);
      for (const query of [`${tag}m${target}`, drawQuery(tc, tag)]) {
        const expected = await pollFor(
          async () => (await deployment.searchTitles(query)).toSorted(),
          (titles) => !query.endsWith(`m${target}`) || titles.includes(after),
          30_000,
        );
        expect(await matchesFor(page, query, expected), query).toEqual(expected);
      }
      await context.close();
    }, settings(3));
  }, 900_000);
});
