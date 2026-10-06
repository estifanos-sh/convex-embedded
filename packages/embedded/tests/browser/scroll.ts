/**
 * The browser demo's document list over drawn lists: it scrolls from the newest document to the
 * oldest, keeps every row it held when the device goes offline at a drawn point of the scroll,
 * reaches the oldest again once back online, and lists a document written at a drawn place in
 * the order with no row lost at a page boundary.
 */
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import type { Browser, BrowserContext, Page } from "playwright";

import {
  openDemoPage,
  pollFor,
  readDemoProbe,
  requireDemoDeployment,
  startDemoBrowser,
  startDemoHost,
  waitForDemoSynced,
  type DemoHost,
} from "./harness/demo.js";
import { read as readWallTime } from "../testkit/time.js";

const deployment = requireDemoDeployment();
const runId = `scroll${readWallTime().toString(36)}`;
// Each case drives two browsers over a hosted deployment, so the lane pass draws few of them.
const settings = {
  testCases: Number(process.env["HEGEL_CASES"] ?? 3),
  derandomize: process.env["HEGEL_SOAK"] === undefined,
  database: hegel.Database.disabled,
  suppressHealthCheck: Object.values(hegel.HealthCheck),
};

let browser: Browser;
let host: DemoHost;
let seederContext: BrowserContext;
let seeder: Page;

beforeAll(async () => {
  host = await startDemoHost();
  browser = await startDemoBrowser();
  // A collaborative field's first state is authored on a device, so another device writes them.
  seederContext = await browser.newContext();
  seeder = await openDemoPage(seederContext, host);
}, 180_000);

afterAll(async () => {
  await seederContext?.close();
  await browser?.close();
  await host?.close();
  for (const document of await deployment.allDocuments()) {
    if (document.title.startsWith(runId)) {
      await deployment.removeDocument(document._id).catch(() => undefined);
    }
  }
}, 600_000);

interface Row {
  title: string;
  at: number;
}

/** One drawn list and the device that scrolls it. */
class Scroll {
  readonly rows: Row[] = [];

  constructor(
    readonly prefix: string,
    readonly page: Page,
    readonly context: BrowserContext,
  ) {}

  /** The titles newest first, as the list shows them once it reaches its end. */
  get expected(): string[] {
    return this.rows.toSorted((left, right) => right.at - left.at).map(({ title }) => title);
  }

  /** Scrolls to the list's end until `done` holds or `timeoutMs` passes; answers the run's rows. */
  async until(done: (listed: string[]) => boolean, timeoutMs: number): Promise<string[]> {
    return await pollFor(
      async () => {
        const listed = await this.page.evaluate(() => {
          const list = document.querySelector(".documentList");
          list?.scrollTo({ top: list.scrollHeight });
          return Array.from(document.querySelectorAll("button.documentRowSelect"), (row) =>
            String(row.getAttribute("title")),
          );
        });
        return listed.filter((title) => title.startsWith(this.prefix));
      },
      done,
      timeoutMs,
    );
  }

  /** What the list shows beside its rows, for a failure to name. */
  async state(): Promise<string> {
    return await this.page.evaluate(() =>
      [".documentList", ".sidebarError"]
        .map((selector) => document.querySelector(selector)?.textContent?.slice(0, 400) ?? "")
        .join(" | "),
    );
  }

  async offline(value: boolean): Promise<void> {
    await this.context.setOffline(value);
    const status = await pollFor(
      async () =>
        await this.page.evaluate(
          () =>
            (
              globalThis as unknown as {
                __convexEmbeddedDemoClient?: {
                  connection: { get(): { replication: { status: string } } };
                };
              }
            ).__convexEmbeddedDemoClient?.connection.get() ?? null,
        ),
      (state) => (state?.replication.status === "online") !== value,
      60_000,
    );
    expect(
      (status?.replication.status === "online") !== value,
      JSON.stringify({
        status,
        probe: await readDemoProbe(this.page),
        state: await this.state(),
      }),
    ).toBe(true);
  }
}

async function write(rows: readonly Row[]): Promise<void> {
  await seeder.evaluate(async (rows) => {
    const client = (
      globalThis as unknown as {
        __convexEmbeddedDemoClient: {
          mutation(name: string, args: Record<string, unknown>): Promise<unknown>;
        };
      }
    ).__convexEmbeddedDemoClient;
    await Promise.all(
      rows.map(({ title, at }) => client.mutation("documents:write", { title, updatedAt: at })),
    );
  }, rows);
  await waitForDemoSynced(seeder);
}

let run = 0;

/**
 * The law for one drawn case: `count` documents, going offline once `held` rows are listed, and
 * one more document written at `place` in the order (`count` puts it on top).
 */
async function scroll(count: number, held: number, place: number): Promise<void> {
  run += 1;
  const prefix = `${runId}c${run} `;
  const base = readWallTime() - (count + 1) * 1_000;
  const context = await browser.newContext();
  console.log(`scroll case ${JSON.stringify({ count, held, place })}`);
  let phase = "write";
  let listed: string[] = [];
  try {
    const list = new Scroll(prefix, await openDemoPage(context, host), context);
    for (let index = 0; index < count; index += 1) {
      list.rows.push({
        title: `${prefix}entry ${String(index).padStart(3, "0")}`,
        at: base + index * 1_000,
      });
    }
    await write(list.rows);
    const expected = list.expected;

    // The list opened before the documents were written, so it waits for the newest to reach it.
    phase = "before";
    const before = await list.until(
      (rows) => rows.length >= held && rows[0] === expected[0],
      180_000,
    );
    listed = before;
    expect(before).toEqual(expected.slice(0, before.length));
    phase = "offline";
    await list.offline(true);
    // Offline, a list that held fewer than every row cannot reach them all; it is read once.
    const kept = await list.until((rows) => rows.length === count, held === count ? 60_000 : 0);
    listed = kept;
    expect(kept.slice(0, before.length)).toEqual(before);
    expect(kept).toEqual(expected.slice(0, kept.length));
    phase = "online";
    await list.offline(false);
    listed = await list.until((rows) => rows.length === count, 180_000);
    expect(listed, await list.state()).toEqual(expected);

    const inserted = {
      title: `${prefix}entry inserted`,
      at: place === count ? readWallTime() : base + place * 1_000 - 500,
    };
    list.rows.push(inserted);
    phase = "insert";
    await write([inserted]);
    listed = await list.until((rows) => rows.length === list.rows.length, 180_000);
    expect(listed).toEqual(list.expected);
  } catch (error) {
    // The draw and what the list showed, so a failure that does not repeat on replay is kept.
    console.error(
      `scroll case failed: ${JSON.stringify({ count, held, place, phase, listed: listed.length })}`,
      listed.map((title) => title.slice(prefix.length)).join(","),
      error,
    );
    throw error;
  } finally {
    await context.close();
  }
}

describe("browser demo document list", () => {
  test("over a drawn list, offline point and insert, the list reaches every document newest first, keeps what it held offline, and loses no row at a page boundary", async () => {
    await hegel.testAsync(async (tc) => {
      const count = tc.draw(gs.integers({ minValue: 100, maxValue: 200 }));
      const held = tc.draw(gs.integers({ minValue: 1, maxValue: count }));
      const place = tc.draw(gs.integers({ minValue: 0, maxValue: count }));
      await scroll(count, held, place);
    }, settings);
  }, 3_600_000);

  // Shrunk counterexample: offline right after the first row lists, then back online.
  test("offline after the first row, then online, the list reaches every document", async () => {
    await scroll(100, 1, 0);
  }, 900_000);
});
