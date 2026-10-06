/**
 * Signing in on a device that already holds documents: the device moves to the identity's own
 * partition of its store and every field keeps replicating, before and after a reload, in both
 * directions with a device that never signed in.
 */
import { afterAll, beforeAll, expect, test } from "vitest";
import type { Browser, BrowserContext, Page } from "playwright";

import {
  createDemoDocument,
  openDemoPage,
  pollFor,
  readDemoBody,
  readDemoProbe,
  readDemoState,
  requireDemoDeployment,
  selectDemoDocument,
  startDemoBrowser,
  startDemoHost,
  waitForDemoSynced,
  writeDemoBody,
  type DemoHost,
} from "./harness/demo.js";

const deployment = requireDemoDeployment();
const contexts: BrowserContext[] = [];
const created: string[] = [];
/** Every device the test opened, by name, so a failure shows each one's state. */
const devices = new Map<string, Page>();
let browser: Browser;
let host: DemoHost;

beforeAll(async () => {
  host = await startDemoHost();
  browser = await startDemoBrowser();
}, 180_000);

afterAll(async () => {
  for (const context of contexts) await context.close();
  for (const id of created) await deployment.removeDocument(id).catch(() => undefined);
  await browser?.close();
  await host?.close();
}, 120_000);

async function device(name: string): Promise<Page> {
  const context = await browser.newContext();
  contexts.push(context);
  const page = await openDemoPage(context, host);
  devices.set(name, page);
  return page;
}

async function signIn(page: Page, name: string): Promise<void> {
  await page.locator('input[aria-label="Your name"]').fill(name);
  await page.locator('button[aria-label="Sign in"]').click();
  await page.locator('.signIn[data-auth="accepted"]').waitFor({ timeout: 60_000 });
}

async function holds(page: Page, id: string, words: string[], what: string): Promise<void> {
  const body = await pollFor(
    async () => await readDemoBody(page).catch(() => ""),
    (text) => words.every((word) => text.includes(word)),
    60_000,
  );
  if (!words.every((word) => body.includes(word))) {
    const states: Record<string, unknown> = {};
    for (const [name, held] of devices) states[name] = await readDemoState(held);
    throw new Error(
      `${what}: ${JSON.stringify({
        body,
        alert: await page.locator(".sidebarError").allInnerTexts(),
        hosted: await deployment.blockTexts(id),
        devices: states,
      })}`,
    );
  }
}

async function refused(page: Page): Promise<string[]> {
  const probe = await readDemoProbe(page);
  return [...probe.errors, ...probe.replication].filter((line) =>
    /foreignField|EMBEDDED_REPLICATION|INADMISSIBLE/.test(line),
  );
}

test("signing in after the device holds data keeps every field replicating", async () => {
  const a = await device("a");
  const title = `signlater ${Date.now().toString(36)}`;
  const id = await createDemoDocument(a, deployment, title);
  created.push(id);
  await writeDemoBody(a, "before ");
  await waitForDemoSynced(a);

  await signIn(a, "Ada");
  await selectDemoDocument(a, title);
  await holds(a, id, ["before"], "a once signed in");
  await writeDemoBody(a, "after ");
  await waitForDemoSynced(a);
  await holds(a, id, ["before", "after"], "a after writing signed in");

  const b = await device("b");
  await selectDemoDocument(b, title);
  await holds(b, id, ["before", "after"], "b after a signed in");
  await writeDemoBody(b, "fromb ");
  await waitForDemoSynced(b);
  await holds(a, id, ["before", "after", "fromb"], "a after b wrote");

  await a.reload();
  await selectDemoDocument(a, title);
  await holds(a, id, ["before", "after", "fromb"], "a after reload");
  await writeDemoBody(a, "reloaded ");
  await waitForDemoSynced(a);
  await holds(b, id, ["before", "after", "fromb", "reloaded"], "b after a reloaded");

  expect(await refused(a)).toEqual([]);
  expect(await refused(b)).toEqual([]);
}, 300_000);
