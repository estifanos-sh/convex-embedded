/**
 * The browser demo's document details across devices: likes (a count) and tags (a set) written
 * as plain values converge whatever each device wrote, online or offline; only a signed-in
 * device changes a document's review status; and a status change the deployment refuses is kept
 * as a `conflict` or `rejected` revision the revisions panel lists and restores, the restored
 * value reaching every device.
 */
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterAll, afterEach, beforeAll, describe, expect, test } from "vitest";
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
  type DemoHost,
} from "./harness/demo.js";
import { read as readWallTime } from "../testkit/time.js";

const deployment = requireDemoDeployment();
const runId = `details${readWallTime().toString(36)}`;
// Each case drives two browsers over a hosted deployment, so the lane pass draws few of them.
const settings = {
  testCases: Number(process.env["HEGEL_CASES"] ?? 3),
  derandomize: process.env["HEGEL_SOAK"] === undefined,
  database: hegel.Database.disabled,
  suppressHealthCheck: Object.values(hegel.HealthCheck),
};
const TAGS = ["alpha", "beta", "gamma"] as const;
const created: string[] = [];
const contexts: BrowserContext[] = [];
let titles = 0;

let browser: Browser;
let host: DemoHost;

beforeAll(async () => {
  host = await startDemoHost();
  browser = await startDemoBrowser();
}, 180_000);

afterEach(async () => {
  for (const context of contexts.splice(0)) await context.close();
});

afterAll(async () => {
  await browser?.close();
  await host?.close();
  for (const id of created.splice(0)) await deployment.removeDocument(id).catch(() => undefined);
}, 120_000);

/**
 * A device: its own browser context, so its own store. A device given a name opens signed in as
 * it, as a returning reviewer's does.
 */
async function device(name?: string): Promise<{ context: BrowserContext; page: Page }> {
  const context = await browser.newContext();
  contexts.push(context);
  if (name !== undefined) {
    await context.addInitScript((signed) => {
      localStorage.setItem("convex-embedded-demo:name", signed);
    }, name);
  }
  return { context, page: await openDemoPage(context, host) };
}

async function create(page: Page, label: string): Promise<{ id: string; title: string }> {
  const title = `${runId} ${label} ${(titles += 1)}`;
  const id = await createDemoDocument(page, deployment, title);
  created.push(id);
  return { id, title };
}

async function signIn(page: Page, name: string): Promise<void> {
  await page.locator('input[aria-label="Your name"]').fill(name);
  await page.locator('button[aria-label="Sign in"]').click();
  await signedIn(page);
}

async function signedIn(page: Page): Promise<void> {
  await page.locator('.signIn[data-auth="accepted"]').waitFor({ timeout: 60_000 });
}

async function likes(page: Page): Promise<number | null> {
  const shown = await page.locator("[data-likes]").getAttribute("data-likes");
  return shown === null || shown === "" ? null : Number(shown);
}

async function tags(page: Page): Promise<string[]> {
  const shown = await page
    .locator(".metaTag[data-tag]")
    .evaluateAll((items) => items.map((item) => item.getAttribute("data-tag") ?? ""));
  return shown.sort();
}

async function status(page: Page): Promise<string> {
  return await page.locator('select[aria-label="Review status"]').inputValue();
}

async function setStatus(page: Page, next: string): Promise<void> {
  const select = page.locator('select[aria-label="Review status"]');
  await page.waitForFunction(
    () =>
      !(document.querySelector('select[aria-label="Review status"]') as HTMLSelectElement | null)
        ?.disabled,
    null,
    { timeout: 60_000 },
  );
  await select.selectOption(next);
}

async function until<T>(read: () => Promise<T>, expected: T, what: string): Promise<void> {
  const found = await pollFor(
    read,
    (value) => JSON.stringify(value) === JSON.stringify(expected),
    60_000,
  );
  expect(found, what).toEqual(expected);
}

async function openRevisions(page: Page): Promise<void> {
  await page.locator('button[aria-label="Open revisions"]').click();
  await page.locator('[role="dialog"][aria-label="Revisions"]').waitFor();
}

/** Restores the one revision of `origin` the panel lists, after checking what it holds. */
async function restore(page: Page, origin: string, holds: string): Promise<void> {
  await openRevisions(page);
  const rows = page.locator(`.historyRow[data-origin="${origin}"]`);
  await rows.first().waitFor({ timeout: 60_000 });
  expect(await rows.count()).toBe(1);
  await rows.first().click();
  expect(await page.locator('.revisionFields dd[data-field="status"]').innerText()).toBe(holds);
  await page.locator(".historyActions button", { hasText: "Restore revision" }).click();
  await rows.first().waitFor({ state: "detached", timeout: 60_000 });
  await page.locator('button[aria-label="Close revisions"]').click();
}

describe("browser demo document details", () => {
  test("likes and tags written on two devices converge on both", async () => {
    const a = await device();
    const b = await device();
    await hegel.testAsync(async (tc) => {
      const likedA = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const likedB = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const taggedA = tc.draw(gs.arrays(gs.sampledFrom(TAGS), { maxSize: 3 }));
      const taggedB = tc.draw(gs.arrays(gs.sampledFrom(TAGS), { maxSize: 3 }));
      const offline = tc.draw(gs.booleans());
      const { id, title } = await create(a.page, "meta");
      await selectDemoDocument(b.page, title);
      await until(() => likes(b.page), 0, "a new document has no likes");
      if (offline) await b.context.setOffline(true);
      const edit = async (page: Page, liked: number, tagged: readonly string[]) => {
        for (let like = 0; like < liked; like += 1) {
          await page.locator('button[aria-label="Like document"]').click();
        }
        for (const tag of tagged) {
          await page.locator('input[aria-label="Add tag"]').fill(tag);
          await page.locator('input[aria-label="Add tag"]').press("Enter");
        }
      };
      await Promise.all([edit(a.page, likedA, taggedA), edit(b.page, likedB, taggedB)]);
      if (offline) await b.context.setOffline(false);
      const total = likedA + likedB;
      const union = [...new Set([...taggedA, ...taggedB])].sort();
      for (const page of [a.page, b.page]) {
        await until(() => likes(page), total, "every like counts once on every device");
        await until(() => tags(page), union, "every device holds every tag added");
      }
      await until(
        async () => {
          const meta = await deployment.getMeta(id);
          return { likes: meta.likes, tags: [...meta.tags].sort() };
        },
        { likes: total, tags: union },
        "the deployment holds what the devices converged on",
      );
      const removed = union[0];
      if (removed !== undefined) {
        await a.page.locator(`button[aria-label="Remove tag ${removed}"]`).click();
        await until(() => tags(b.page), union.slice(1), "a removed tag leaves every device");
      }
    }, settings);
  }, 600_000);

  test("only a signed-in device changes a document's status", async () => {
    const a = await device();
    const b = await device();
    await signIn(a.page, "Ada");
    const { id, title } = await create(a.page, "signin");
    await setStatus(a.page, "review");
    await selectDemoDocument(b.page, title);
    await until(() => status(b.page), "review", "another device sees the status");
    expect(await b.page.locator(".metaReviewer").getAttribute("data-reviewer")).toBe("Ada");
    expect(
      await b.page.locator('select[aria-label="Review status"]').isDisabled(),
      "a signed-out device cannot review",
    ).toBe(true);
    expect(await deployment.getReview(id)).toEqual({ status: "review", reviewer: "Ada" });
    await expect(deployment.updateReviewUnauthenticated(id, "draft")).rejects.toThrow(
      /UNAUTHENTICATED/,
    );
    await a.page.locator('button[aria-label="Sign out"]').click();
    await a.page.locator('.signIn[data-auth="signed-out"]').waitFor();
  }, 300_000);

  test("a status change that lost the race is kept as a conflict and restored everywhere", async () => {
    const a = await device("Ada");
    const b = await device("Bea");
    await signedIn(a.page);
    await signedIn(b.page);
    const { id, title } = await create(a.page, "conflict");
    await selectDemoDocument(b.page, title);
    await until(() => status(b.page), "draft", "both devices start from a draft");
    await b.context.setOffline(true);
    await setStatus(b.page, "published");
    await setStatus(a.page, "review");
    await until(async () => (await deployment.getReview(id))?.status, "review", "A lands first");
    await b.context.setOffline(false);
    await waitForDemoSynced(b.page);
    await until(() => status(b.page), "review", "the device that lost the race shows the winner");
    await restore(b.page, "conflict", "published");
    await until(() => status(a.page), "published", "the restored value reaches the other device");
    await until(async () => (await deployment.getReview(id))?.status, "published", "and lands");
  }, 300_000);

  test("a status change the app refused on replay is kept as rejected and restored everywhere", async () => {
    const a = await device("Ada");
    const b = await device("Bea");
    await signedIn(a.page);
    await signedIn(b.page);
    const { id, title } = await create(a.page, "rejected");
    await setStatus(a.page, "review");
    await selectDemoDocument(b.page, title);
    await until(() => status(b.page), "review", "both devices hold the review");
    await b.context.setOffline(true);
    await setStatus(b.page, "draft");
    await setStatus(a.page, "published");
    await until(async () => (await deployment.getReview(id))?.status, "published", "published");
    await b.context.setOffline(false);
    await waitForDemoSynced(b.page);
    await until(() => status(b.page), "published", "a published document is final");
    await restore(b.page, "rejected", "draft");
    await until(() => status(a.page), "draft", "the restored value reaches the other device");
    await until(async () => (await deployment.getReview(id))?.status, "draft", "and lands");
  }, 300_000);
});
