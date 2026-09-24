/**
 * The soak: several Chromium devices on one document, round after round, measured as a person
 * would feel it — how long a keystroke takes to show up on the other screens, how long a document
 * takes to open, whether every device still agrees at the end of each round — with a device
 * reloaded now and then to make sure the rest carry on.
 *
 * `SOAK_CLIENTS` devices (default 4), `SOAK_ROUNDS` rounds (default 6), or `SOAK_MINUTES` as a
 * wall-clock cap. Every round prints its percentiles; the run fails on the thresholds at the end.
 */
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import type { Browser, BrowserContext, Page } from "playwright";

import {
  createDemoDocument,
  openDemoPage,
  pageFailures,
  readDemoBody,
  readDemoProbe,
  requireDemoDeployment,
  selectDemoDocument,
  startDemoBrowser,
  startDemoHost,
  waitForDemoReady,
  waitForDemoSynced,
  type DemoHost,
} from "../browser/harness/demo.js";
import { read as readWallTime } from "../testkit/time.js";
import { at, first, text } from "../testkit/value.js";
import "../testkit/browser/globals.js";

const clientsWanted = Number(process.env.SOAK_CLIENTS ?? 4);
const roundsWanted = Number(process.env.SOAK_ROUNDS ?? 6);
const minutesCap = Number(process.env.SOAK_MINUTES ?? 0);
const typingDelayMs = Number(process.env.SOAK_KEY_MS ?? 25);

/** What "snappy" means here, in milliseconds on the other device's screen. */
const PROPAGATION_P50_MS = 500;
const PROPAGATION_P95_MS = 1_500;
const OPEN_P95_MS = 400;

const runId = `soak${readWallTime().toString(36).slice(-6)}`;
const deployment = requireDemoDeployment();

let host: DemoHost;
let browser: Browser;
const contexts: BrowserContext[] = [];
const pages: Page[] = [];
const createdIds: string[] = [];

interface Sample {
  round: number;
  kind: "propagation" | "open" | "reload";
  from?: number;
  to?: number;
  ms: number;
}
const samples: Sample[] = [];

function percentile(values: number[], p: number): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor((sorted.length - 1) * p))] ?? 0;
}

function summary(values: number[]): string {
  if (values.length === 0) return "n=0";
  return `n=${values.length} p50=${percentile(values, 0.5)} p95=${percentile(values, 0.95)} max=${Math.max(...values)}`;
}

/** The device at `index`; the run holds one per client wanted. */
function device(index: number): Page {
  const page = pages[index];
  if (page === undefined) throw new Error(`no device ${index}`);
  return page;
}

/** Type at the end of the document: the last block is clicked, not the editor's middle. */
async function typeSlowly(page: Page, text: string): Promise<number> {
  const editor = page.locator(".bn-editor").first();
  await editor.waitFor({ state: "visible" });
  const blocks = editor.locator("[data-content-type]");
  if ((await blocks.count()) > 0) await blocks.last().click();
  else await editor.click();
  await page.keyboard.press("End");
  await page.keyboard.type(text, { delay: typingDelayMs });
  return Date.now();
}

async function waitForText(page: Page, text: string, timeoutMs: number): Promise<number> {
  await page.waitForFunction(
    (needle) => document.querySelector(".bn-editor")?.textContent?.includes(needle) === true,
    text,
    { polling: "raf", timeout: timeoutMs },
  );
  return Date.now();
}

async function openTimed(page: Page, title: string, expected: string): Promise<number> {
  const row = page.locator(`button.documentRowSelect[title=${JSON.stringify(title)}]`);
  await row.first().waitFor({ state: "visible" });
  const started = await page.evaluate(() => performance.now());
  await row.first().click();
  await page.waitForFunction(
    (needle) => document.querySelector(".bn-editor")?.textContent?.includes(needle) === true,
    expected,
    { polling: "raf", timeout: 60_000 },
  );
  return Math.round((await page.evaluate(() => performance.now())) - started);
}

function log(line: string): void {
  process.stderr.write(`${line}\n`);
}

beforeAll(async () => {
  host = await startDemoHost();
  browser = await startDemoBrowser("chromium");
  for (let index = 0; index < clientsWanted; index++) {
    const context = await browser.newContext();
    contexts.push(context);
    pages.push(await openDemoPage(context, host));
  }
}, 180_000);

afterAll(async () => {
  for (const context of contexts) await context.close().catch(() => undefined);
  await browser?.close();
  await host?.close();
  for (const id of createdIds) await deployment.removeDocument(id).catch(() => undefined);
}, 120_000);

describe("soak", () => {
  test(`${clientsWanted} devices, ${roundsWanted} rounds`, async () => {
    const shared = `${runId} shared`;
    const sharedId = await createDemoDocument(device(0), deployment, shared);
    createdIds.push(sharedId);
    await typeSlowly(device(0), `${runId} opening line`);
    await waitForDemoSynced(device(0));
    const personal: string[] = [];
    for (const [index, page] of pages.entries()) {
      const title = `${runId} personal ${index}`;
      createdIds.push(await createDemoDocument(page, deployment, title));
      await typeSlowly(page, `${runId} personal body ${index}`);
      await waitForDemoSynced(page);
      personal.push(title);
    }
    for (const [index, page] of pages.entries()) {
      const ms = await openTimed(page, shared, "opening line");
      samples.push({ round: 0, kind: "open", to: index, ms });
    }
    const armTrace = (page: Page) =>
      page.evaluate(() => {
        globalThis.__demoBodyTrace = [];
      });
    await Promise.all(pages.map(armTrace));
    log(
      `soak ${runId}: ${clientsWanted} devices ready; cold shared open ${summary(samples.map((s) => s.ms))}`,
    );

    const startedAt = Date.now();
    const tokens: string[] = [];
    for (let round = 1; round <= roundsWanted; round++) {
      if (minutesCap > 0 && Date.now() - startedAt > minutesCap * 60_000) break;
      const roundTokens = pages.map((_, index) => `${runId}r${round}c${index}`);
      tokens.push(...roundTokens);

      // Every device types its own line into the shared document at the same time, its token
      // last. The clock starts when the token's final keystroke lands and stops when the token is
      // on each other screen.
      const finished = await Promise.all(
        pages.map((page, index) =>
          typeSlowly(page, `\n${"word ".repeat(6)}${text(at(roundTokens, index))}`),
        ),
      );
      await Promise.all(
        pages.flatMap((page, observer) =>
          roundTokens.map(async (token, typist) => {
            if (typist === observer) return;
            const seen = await waitForText(page, token, 60_000);
            samples.push({
              round,
              kind: "propagation",
              from: typist,
              to: observer,
              ms: seen - (finished[typist] ?? seen),
            });
          }),
        ),
      );

      // Each device steps away to its own document and comes back; both opens are warm.
      for (const [index, page] of pages.entries()) {
        await openTimed(page, text(at(personal, index)), `personal body ${index}`);
        const ms = await openTimed(page, shared, text(at(roundTokens, index)));
        samples.push({ round, kind: "open", to: index, ms });
      }

      // One device is reloaded each third round and must come back with everything.
      if (round % 3 === 0) {
        const index = (round / 3 - 1) % pages.length;
        const page = device(index);
        const started = Date.now();
        await page.reload();
        await waitForDemoReady(page);
        await selectDemoDocument(page, shared);
        for (const token of tokens) await waitForText(page, token, 60_000);
        samples.push({ round, kind: "reload", to: index, ms: Date.now() - started });
        await armTrace(page);
      }

      await Promise.all(pages.map((page) => waitForDemoSynced(page)));
      for (const [index, page] of pages.entries()) {
        const body = await readDemoBody(page);
        const missing = tokens.filter((token) => !body.includes(token));
        if (missing.length > 0) {
          const bodies = await Promise.all(pages.map((other) => readDemoBody(other)));
          const probe = await readDemoProbe(page);
          const lost = first(missing, "missing token").slice(0, -1);
          for (const [other, otherPage] of pages.entries()) {
            const trace = await otherPage.evaluate(() => globalThis.__demoBodyTrace ?? []);
            const interesting = trace.filter(
              (event) =>
                event.kind === "commit-failed" ||
                event.kind === "apply-rejected" ||
                (event.kind === "commit" &&
                  JSON.stringify(at(event, "targets") ?? "").includes(lost)),
            );
            log(`trace device ${other}: ${JSON.stringify(interesting).slice(0, 4000)}`);
          }
          log(
            `DIVERGENCE device ${index} after round ${round} missing ${JSON.stringify(missing)}\nbody=${JSON.stringify(body)}\nothers=${JSON.stringify(bodies.map((b) => b.replace(/\n+/g, " | ")))}\nsettlements=${JSON.stringify(probe.settlements.map((s) => `${s.functionName}:${s.outcome}`))}\nstates=${JSON.stringify({ local: probe.local, replication: probe.replication, errors: probe.errors })}`,
          );
          // Whether the field or only the page lost it: a reload reads the field afresh.
          await page.reload();
          await waitForDemoReady(page);
          await selectDemoDocument(page, shared);
          await page.waitForTimeout(3_000);
          const reread = await readDemoBody(page);
          log(
            `after reload device ${index} still missing ${JSON.stringify(missing.filter((token) => !reread.includes(token)))}\nreread=${JSON.stringify(reread.replace(/\n+/g, " | "))}`,
          );
        }
        expect(missing, `device ${index} holds every token after round ${round}`).toEqual([]);
        const probe = await readDemoProbe(page);
        const failed = probe.settlements.filter((settlement) => settlement.outcome !== "applied");
        if (
          failed.length > 0 ||
          probe.errors.length > 0 ||
          pageFailures(page).length > 0 ||
          probe.local.length > 2 ||
          probe.replication.length > 2
        ) {
          log(
            `DEVICE ${index} after round ${round}: local=${JSON.stringify(probe.local)} replication=${JSON.stringify(probe.replication)} errors=${JSON.stringify(probe.errors)} failures=${JSON.stringify(pageFailures(page))} settlements=${JSON.stringify(
              probe.settlements.map(
                (settlement) =>
                  `${settlement.functionName}:${settlement.outcome}${settlement.cause ? ` ${settlement.cause.slice(0, 160)}` : ""}`,
              ),
            )}`,
          );
        }
        expect(pageFailures(page), `device ${index} failures`).toEqual([]);
        expect(probe.local.at(-1), `device ${index} local runtime`).toBe("ready");
        expect(probe.replication.at(-1), `device ${index} replication`).toBe("online");
        expect(failed, `device ${index} settlements`).toEqual([]);
      }

      const roundSamples = samples.filter((sample) => sample.round === round);
      const hosted = (await Promise.all(pages.map((page) => readDemoProbe(page)))).flatMap(
        (probe) =>
          probe.settlements
            .filter((settlement) => settlement.functionName === "documents:updateBody")
            .map((settlement) => settlement.hostedMs ?? 0),
      );
      log(
        `round ${round}: propagation ${summary(
          roundSamples.filter((s) => s.kind === "propagation").map((s) => s.ms),
        )} | open ${summary(roundSamples.filter((s) => s.kind === "open").map((s) => s.ms))} | reload ${summary(
          roundSamples.filter((s) => s.kind === "reload").map((s) => s.ms),
        )} | push hosted ${summary(hosted)} | tokens ${tokens.length}`,
      );
    }

    const propagation = samples.filter((s) => s.kind === "propagation").map((s) => s.ms);
    const opens = samples.filter((s) => s.kind === "open" && s.round > 0).map((s) => s.ms);
    log(`soak ${runId} done: propagation ${summary(propagation)} | warm open ${summary(opens)}`);
    expect(percentile(propagation, 0.5)).toBeLessThanOrEqual(PROPAGATION_P50_MS);
    expect(percentile(propagation, 0.95)).toBeLessThanOrEqual(PROPAGATION_P95_MS);
    expect(percentile(opens, 0.95)).toBeLessThanOrEqual(OPEN_P95_MS);
    await Promise.all(
      pages.map(async (page) => {
        const retained = await deployment.listRetainedRevs(sharedId);
        expect(retained).toEqual([]);
        expect(await page.locator(".syncStatus").getAttribute("aria-label")).toBe("Synced");
      }),
    );
  }, 3_600_000);
});
