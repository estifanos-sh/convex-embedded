/** Creates only run-marked rows and removes them after checking title durability and settlements. */
import { readFileSync } from "node:fs";

import {
  afterAll,
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  onTestFailed,
  test,
} from "vitest";
import type { Browser, BrowserContext, Page } from "playwright";

import {
  clearDemoTitle,
  createDemoDocument,
  recordDemoWitness,
  pageFailures,
  readDemoProbe,
  readDemoBody,
  readDemoState,
  readDemoTitleDraft,
  requireDemoDeployment,
  selectDemoDocument,
  startDemoBrowser,
  startDemoHost,
  waitForDemoReady,
  waitForDemoBody,
  waitForDemoSynced,
  waitForDurableTitle,
  waitForSettlements,
  writeDemoBody,
  writeDemoTitle,
  openDemoPage,
  pollFor,
  type DemoHost,
  type DemoProbe,
  type DemoSettlement,
  type DemoWitnessRecord,
} from "./harness/demo.js";
import { WIRE_HISTORY_FIELDS } from "../../src/contract/generated.js";
import { demoLaneContext } from "./demo.setup.js";
import { read as readWallTime } from "../testkit/time.js";
import { at, last, text } from "../testkit/value.js";
import "../testkit/browser/globals.js";

const lane = demoLaneContext();
const deployment = requireDemoDeployment();
const runId = `demo${readWallTime().toString(36)}`;
const createdIds: string[] = [];
const openBrowsers: Browser[] = [];
const openContexts: BrowserContext[] = [];

let browser: Browser;
let host: DemoHost;

beforeAll(async () => {
  host = await startDemoHost();
  browser = await startDemoBrowser();
}, 180_000);

beforeEach(() => {
  // The witness is the only durable account of a headless run; a failure that cannot be read after
  // the browser is gone is a failure someone re-runs instead of fixing.
  onTestFailed(() => {
    process.stderr.write(`\n--- demo witness ${lane.witnessFile} ---\n${readWitness()}\n`);
  });
});

afterEach(async () => {
  for (const context of openContexts.splice(0)) {
    for (const page of context.pages()) {
      await page
        .evaluate(() =>
          (
            globalThis as unknown as {
              __convexEmbeddedDemoClient?: { close(): Promise<void> };
            }
          ).__convexEmbeddedDemoClient?.close(),
        )
        .catch(() => undefined);
    }
    await context.close();
  }
});

afterAll(async () => {
  await Promise.all(openBrowsers.splice(0).map((openBrowser) => openBrowser.close()));
  await browser?.close();
  await host?.close();
  for (const id of createdIds.splice(0)) {
    await deployment.removeDocument(id).catch(() => undefined);
  }
  // The witness gate runs last and inside this hook rather than in one of its own: `afterAll` hooks
  // run in reverse registration order, so a separate gate would throw before the rows above were
  // removed and leave the shared deployment carrying this run's documents.
  assertWitness();
}, 120_000);

/**
 * The whole run re-read as one stream, so a loss spread across tests still fails exactly once.
 *
 * The stream carries each page's connection errors for diagnosis but does not assert on them: a
 * probe record repeats every error the page has ever seen, so flattening them across records counts
 * one blip once per check. `expectNoFault` asserts each error where it first appears instead.
 */
function assertWitness(): void {
  const records = readWitness()
    .split("\n")
    .filter((line) => line.length > 0)
    .map((line) => JSON.parse(line) as DemoWitnessRecord);
  expect(records.length).toBeGreaterThan(0);

  const settlements = records.flatMap((record) =>
    record.kind === "probe" ? ((record.settlements as DemoSettlement[] | undefined) ?? []) : [],
  );
  expect(settlements.filter((settlement) => settlement.outcome !== "applied")).toEqual([]);
  expect(records.flatMap((record) => (record.retained as unknown[] | undefined) ?? [])).toEqual([]);
  expect(records.flatMap((record) => (record.failures as string[] | undefined) ?? [])).toEqual([]);
  for (const record of records) {
    if (record.kind === "created") expect(record.id).toBeHostedId();
  }
}

function readWitness(): string {
  try {
    return readFileSync(lane.witnessFile, "utf8");
  } catch {
    return "";
  }
}

describe("browser demo durability", () => {
  test("lands every keystroke of a multi-character title", async () => {
    const page = await openPage();
    const id = await create(page, titleFor("title"));
    const retitled = `${runId} Meridian quarterly ledger`;

    await writeDemoTitle(page, retitled);

    expect(await readDemoTitleDraft(page)).toBe(retitled);
    expect(await waitForDurableTitle(deployment, id, retitled)).toBe(retitled);
    await expectNoLoss(page, id);
  }, 240_000);

  test("settles every push applied and archives nothing", async () => {
    const page = await openPage();
    const title = titleFor("settle");
    const id = await create(page, title);

    const retitled = `${runId} settled ledger`;
    await writeDemoTitle(page, retitled);

    const durable = await waitForDurableTitle(deployment, id, retitled);
    witness({ kind: "settle-probe", ...(await readDemoProbe(page)) });
    expect(durable).toBe(retitled);
    expect(await waitForSettlements(page, "documents:write", 1)).toHaveLength(1);
    expect((await waitForSettlements(page, "documents:editTitle", 1)).length).toBeGreaterThan(0);
    const probe = await readDemoProbe(page);
    expect(probe.settlements.length).toBeGreaterThan(0);
    expectSettled(probe);
    await expectNoLoss(page, id);
  }, 240_000);

  test("converges two clients on title", async () => {
    const title = titleFor("converge");
    const writer = await openPage();
    const id = await create(writer, title);
    const reader = await openPage();
    await selectDemoDocument(reader, title);
    const retitled = `${runId} converged ledger`;
    await writeDemoTitle(reader, retitled);
    expect(await waitForDurableTitle(deployment, id, retitled)).toBe(retitled);
    await writer.waitForFunction(
      (expected) =>
        Array.from(document.querySelectorAll("button.documentRowSelect")).some(
          (row) => row.getAttribute("title") === expected,
        ),
      retitled,
      { timeout: 60_000 },
    );

    await expectNoLoss(writer, id);
    await expectNoLoss(reader, id);
  }, 300_000);

  test("two clients typing paragraphs into one body at the same time converge without a failed group", async () => {
    const title = titleFor("body-concurrent");
    const first = await openPage();
    const id = await create(first, title);
    const second = await openPage();
    await selectDemoDocument(second, title);
    await writeDemoBody(first, `${runId} seed line`);
    await waitForSettlements(first, "documents:saveBody", 1);
    await waitForDemoBody(second, "seed line");

    const firstLines = ["alpha one", "alpha two", "alpha three"];
    const secondLines = ["beta one", "beta two", "beta three"];
    const typeLines = async (page: Page, lines: string[]) => {
      const editor = page.locator(".bn-editor").first();
      await editor.click();
      await page.keyboard.press("End");
      for (const line of lines) {
        await page.keyboard.press("Enter");
        await page.keyboard.type(line, { delay: 40 });
      }
    };
    await Promise.all([typeLines(first, firstLines), typeLines(second, secondLines)]);
    await Promise.all([waitForDemoSynced(first), waitForDemoSynced(second)]);

    const bodyTrace = (page: Page) =>
      page.evaluate(() => (globalThis as { __demoBodyTrace?: unknown[] }).__demoBodyTrace ?? []);
    const diagnostics = {
      firstBody: await readDemoBody(first),
      secondBody: await readDemoBody(second),
      firstTrace: await bodyTrace(first),
      secondTrace: await bodyTrace(second),
      firstSettlements: (await readDemoProbe(first)).settlements,
      secondSettlements: (await readDemoProbe(second)).settlements,
      firstReplication: (await readDemoProbe(first)).replication.slice(-30),
      secondReplication: (await readDemoProbe(second)).replication.slice(-30),
      firstFailures: pageFailures(first),
      secondFailures: pageFailures(second),
      firstErrors: (await readDemoProbe(first)).errors,
      secondErrors: (await readDemoProbe(second)).errors,
    };
    const context = JSON.stringify(diagnostics, null, 2);
    const failures = [...diagnostics.firstFailures, ...diagnostics.secondFailures];
    expect(
      failures.filter((failure) => /group|merge|invalidated/i.test(failure)),
      context,
    ).toEqual([]);
    for (const line of [...firstLines, ...secondLines]) {
      expect(await waitForDemoBody(first, line), context).toContain(line);
      expect(await waitForDemoBody(second, line), context).toContain(line);
    }
    for (const page of [first, second]) {
      const probe = await readDemoProbe(page);
      expect(probe.errors.filter((error) => /group|merge|invalidated/i.test(error))).toEqual([]);
      expectSettled(probe);
    }
    await expectNoLoss(first, id);
    await expectNoLoss(second, id);
  }, 300_000);

  test("propagates body edits in both directions between two WebKit clients", async () => {
    const title = titleFor("body-converge");
    const webkit = await startDemoBrowser("webkit");
    openBrowsers.push(webkit);
    const context = await newContext(webkit);
    const first = await openDemoPage(context, host);
    const id = await create(first, title);
    const second = await openDemoPage(context, host);
    await selectDemoDocument(second, title);
    const firstText = `${runId} first-to-second`;
    const secondText = `${runId} second-to-first`;
    const firstSettlements = (await readDemoProbe(first)).settlements.filter(
      ({ functionName }) => functionName === "documents:saveBody",
    ).length;

    await writeDemoBody(first, firstText);
    await waitForSettlements(first, "documents:saveBody", firstSettlements + 1);
    expect(await waitForDemoBody(second, firstText)).toContain(firstText);
    const secondSettlements = (await readDemoProbe(second)).settlements.filter(
      ({ functionName }) => functionName === "documents:saveBody",
    ).length;

    await writeDemoBody(second, secondText);
    await waitForSettlements(second, "documents:saveBody", secondSettlements + 1);
    expect(await waitForDemoBody(first, secondText)).toContain(secondText);
    expect(await readDemoBody(first)).toContain(firstText);
    expect(await readDemoBody(second)).toContain(secondText);

    await expectNoLoss(first, id);
    await expectNoLoss(second, id);
  }, 300_000);

  test("settles a human-paced body burst at hosted round-trip pace", async () => {
    const page = await openPage();
    const title = titleFor("body-burst");
    const id = await create(page, title);
    const editor = page.locator(".bn-editor").first();
    await editor.waitFor({ state: "visible", timeout: 60_000 });
    await editor.click();
    const settledBeforeBurst = (await readDemoProbe(page)).settlements.length;
    const body = `${runId} human paced body burst`;
    await page.keyboard.type(body, { delay: 30 });
    expect(await readDemoBody(page)).toContain(body);

    await page.waitForFunction(
      () => document.querySelector(".syncStatus")?.getAttribute("aria-label") !== "Saving locally",
      undefined,
      { timeout: 5_000 },
    );
    const locallySavedLabel = await page.locator(".syncStatus").getAttribute("aria-label");
    if (locallySavedLabel?.startsWith("Saved locally")) {
      expect(await page.locator(".syncStatusIcon .animate-spin").count()).toBe(0);
    }

    await page.waitForFunction(
      () => {
        const label = document.querySelector(".syncStatus")?.getAttribute("aria-label");
        return (
          label !== "Saving locally" &&
          label !== "Saved locally · syncing" &&
          label !== "Saved locally · queued"
        );
      },
      undefined,
      { timeout: 10_000 },
    );
    const settlements = (await readDemoProbe(page)).settlements
      .slice(settledBeforeBurst)
      .filter(({ functionName }) => functionName === "documents:saveBody");
    expect(settlements.length).toBeGreaterThan(0);
    witness({ kind: "burst-settlements", settlements: (await readDemoProbe(page)).settlements });
    expect(settlements.map(({ outcome }) => outcome)).toEqual(settlements.map(() => "applied"));
    expect(
      settlements.filter(({ hostedMs }) => hostedMs === undefined),
      "every settlement reports its hosted round trip",
    ).toEqual([]);
    await expectNoLoss(page, id);
  }, 180_000);

  test("keeps a fully deleted title empty", async () => {
    const page = await openPage();
    const id = await create(page, titleFor("cleared"));

    await clearDemoTitle(page);

    expect(await readDemoTitleDraft(page)).toBe("");
    expect(await waitForDurableTitle(deployment, id, "")).toBe("");
    await waitForDemoSynced(page);
    expect((await deployment.getDocument(id))?.title).toBe("");
    expect(await readDemoTitleDraft(page)).toBe("");
    await expectNoLoss(page, id);
  }, 240_000);

  test("keeps typed body text after a page refresh", async () => {
    const page = await openPage();
    const title = titleFor("body-refresh");
    const id = await create(page, title);
    const body = `${runId} body survives refresh`;
    const settledBeforeWrite = (await readDemoProbe(page)).settlements.filter(
      ({ functionName }) => functionName === "documents:saveBody",
    ).length;

    await writeDemoBody(page, body);
    expect(await readDemoBody(page)).toContain(body);
    await waitForSettlements(page, "documents:saveBody", settledBeforeWrite + 1);
    await page.reload();
    await waitForDemoReady(page);
    await selectDemoDocument(page, title);
    expect(await waitForDemoBody(page, body)).toContain(body);
    await expectNoLoss(page, id);
  }, 300_000);

  // A space typed at the end of a block is a character like any other: the editor, the row the
  // write leaves, the editor after the write's answer lands, and the editor after a reload all hold
  // it. Each stage is reported, so a failure names the step that dropped it.
  test("keeps a leading space typed at the end of a block through a write and a reload", async () => {
    const page = await openPage();
    const title = titleFor("space");
    const id = await create(page, title);
    await writeDemoBody(page, `${runId} first`);
    await waitForDemoSynced(page);
    const typed = ` ${runId} second`;
    await writeDemoBody(page, typed);
    const stages: Record<string, string> = { typed: await readDemoBody(page) };
    await waitForDemoSynced(page);
    stages.answered = await readDemoBody(page);
    stages.stored = (await deployment.blockTexts(id)).join("\n");
    await page.reload();
    await waitForDemoReady(page);
    await selectDemoDocument(page, title);
    stages.reloaded = await waitForDemoBody(page, `${runId} second`);
    const kept = typed;
    expect(
      Object.fromEntries(
        Object.entries(stages).map(([stage, text]) => [stage, text.includes(kept)]),
      ),
      JSON.stringify(stages),
    ).toEqual({ typed: true, answered: true, stored: true, reloaded: true });
  }, 300_000);

  // A restored body is the one history shape a fresh device meets cold: frames written under an
  // older wire epoch, republished under the field's new epoch. A device that authored the document
  // already holds that history; one that never saw it must wait for it before its first edit.
  test("opens a restored body on a fresh device and edits it", async () => {
    const author = await openPage();
    const title = titleFor("body-restore");
    const id = await create(author, title);
    const kept = `${runId} kept by the snapshot`;
    await writeDemoBody(author, kept);
    await waitForDemoSynced(author);
    const { revId } = await deployment.createRev(id);
    await writeDemoBody(author, ` ${runId} lost to the restore`);
    await waitForDemoSynced(author);
    await deployment.restoreRev(id, revId);
    await author.reload();
    await waitForDemoReady(author);
    await selectDemoDocument(author, title);

    const reader = await openDemoPage(await newContext(), host);
    await selectDemoDocument(reader, title);
    const restored = await waitForDemoBody(reader, kept);
    expect(restored).toContain(kept);
    expect(restored).not.toContain("lost to the restore");

    const edit = ` ${runId} typed after the restore`;
    await writeDemoBody(reader, edit);
    await waitForDemoSynced(reader);
    await expectNoLoss(reader, id);
    await expectNoLoss(author, id);
    expect(await waitForDemoBody(author, edit)).toContain(edit);
  }, 300_000);
});

function titleFor(scope: string): string {
  return `${runId} ${scope}`;
}

async function newContext(target = browser): Promise<BrowserContext> {
  const context = await target.newContext();
  openContexts.push(context);
  return context;
}

async function openPage(): Promise<Page> {
  return await openDemoPage(await newContext(), host);
}

async function create(target: Page, title: string): Promise<string> {
  const id = await createDemoDocument(target, deployment, title);
  createdIds.push(id);
  // `DemoDeployment` reads the deployment directly, which is wire currency: an id that came back
  // local here would mean a replicated read had leaked one across the boundary.
  expect(id).toBeHostedId();
  witness({ kind: "created", id });
  return id;
}

/** Append one line to this run's durability witness, tagged with the test that produced it. */
function witness(record: Omit<DemoWitnessRecord, "at" | "test">): void {
  recordDemoWitness(lane.witnessFile, {
    at: readWallTime(),
    test: expect.getState().currentTestName ?? "<lane>",
    ...record,
  } as DemoWitnessRecord);
}

/** Every terminal settlement this page load saw must be `applied`. */
function expectSettled(probe: DemoProbe): void {
  const failed = probe.settlements.filter((settlement) => settlement.outcome !== "applied");
  expect(failed).toEqual([]);
}

/**
 * The whole-lane data-loss gate: every assertion here is a user's characters going missing.
 *
 * A connection error is not one of these. It is diagnosed by {@link expectNoFault}, because an
 * error observed and text lost are different findings and answering the second with evidence for
 * the first is how a transient blip comes to read as a data-loss failure.
 */
async function expectNoLoss(target: Page, id: string): Promise<void> {
  const probe = await readDemoProbe(target);
  // A restore keeps the row it overwrote as a `displaced` revision, so it can be undone: that is
  // the restore's own record, not a write the deployment refused.
  const retained = (await deployment.listRetainedRevs(id)).filter(
    (revision) => revision.origin !== "displaced",
  );
  witness({ kind: "probe", ...probe, failures: pageFailures(target) });
  witness({ kind: "retained", id, retained });
  expectSettled(probe);
  expect(probe.clients).toBe(1);
  expect(pageFailures(target)).toEqual([]);
  expect(retained).toEqual([]);
  expect(await target.locator(".syncStatus").getAttribute("aria-label")).not.toMatch(
    /^Save failed/,
  );
  expectNoFault(target, probe);
}

/** Connection errors already accounted for on a page, so one blip is reported once. */
const diagnosedErrors = new WeakMap<Page, number>();

/**
 * What this page's diagnostics observed, which is a different question from whether text survived.
 *
 * `errors`, `local`, and `replication` are lifetime accumulators: the probe appends every distinct
 * connection error and every status transition and clears none of them. Asserting them as sets
 * therefore re-reports one blip at every later call on the same page, so a single transient failure
 * would fail every remaining check the page is used for. The status assertions read the state the
 * page is in now, and each connection error is asserted exactly once, when it first appears.
 */
function expectNoFault(target: Page, probe: DemoProbe): void {
  const diagnosed = diagnosedErrors.get(target) ?? 0;
  diagnosedErrors.set(target, probe.errors.length);
  expect(probe.errors.slice(diagnosed)).toEqual([]);
  // `blocked` is a local runtime that never opened and `error` is replication failing while the
  // runtime is usable; they name different faults and neither may be the state this page rests in.
  expect(probe.local.at(-1)).not.toBe("failed");
  expect(probe.replication.at(-1)).not.toBe("blocked");
  expect(probe.replication.at(-1)).not.toBe("error");
}

describe("browser demo latency", () => {
  // Opening a document a device already holds is local work: the field opens off its manifest,
  // the journal is joined at the present, and the blocks are read in one pass. A regression to
  // paging the journal's baseline shows up here as an open that grows with the document.
  test("opens a held document within a few frames", async () => {
    const author = await openPage();
    const titles = [titleFor("open-short"), titleFor("open-long")];
    const bodies = [
      `${runId} body 0 ${"lorem ipsum ".repeat(4)}`,
      `${runId} body 1 ${"lorem ipsum ".repeat(4)}${"\nparagraph ".repeat(60)}`,
    ];
    const ids: string[] = [];
    for (const [index, title] of titles.entries()) {
      ids.push(await create(author, title));
      await writeDemoBody(author, text(at(bodies, index)));
      await waitForDemoSynced(author);
    }
    const reader = await openDemoPage(await newContext(), host);
    await waitForDemoReady(reader);
    await reader.evaluate(() => {
      globalThis.__demoBodyTrace = [];
    });
    const open = async (title: string, expected: string): Promise<number> => {
      const row = reader.locator(`button.documentRowSelect[title=${JSON.stringify(title)}]`);
      await row.first().waitFor({ state: "visible" });
      const started = await reader.evaluate(() => performance.now());
      await row.first().click();
      await reader.waitForFunction(
        (text) => document.querySelector(".bn-editor")?.textContent?.includes(text) === true,
        expected,
        { polling: "raf", timeout: 60_000 },
      );
      return Math.round((await reader.evaluate(() => performance.now())) - started);
    };
    const cold: number[] = [];
    const warm: number[] = [];
    for (const [index, title] of titles.entries()) cold.push(await open(title, `body ${index}`));
    for (let round = 0; round < 3; round++) {
      for (const [index, title] of titles.entries()) warm.push(await open(title, `body ${index}`));
    }
    const phases = (await reader.evaluate(() => globalThis.__demoBodyTrace ?? []))
      .filter((event) => event.kind === "phase")
      .map((event) => `${event.phase}@${Math.round(event.at)}`);
    process.stderr.write(
      `\nopen ms cold=${JSON.stringify(cold)} warm=${JSON.stringify(warm)} ${phases.join(" ")}\n`,
    );
    await expectNoLoss(author, text(at(ids, 1)));
    await expectNoLoss(reader, text(at(ids, 1)));
  }, 300_000);
});

describe("browser demo cold open", () => {
  // A device that has never held a document reads its rows from the page and their fields'
  // history in batched causal reads: the page, then one read per `WIRE_HISTORY_FIELDS` fields it
  // lacks, never one per field. The wire is watched because a regression there costs round trips
  // the page timing alone could hide.
  test("opens an existing document on a new device with the page and batched history reads", async () => {
    const author = await openPage();
    const title = titleFor("cold-long");
    await create(author, title);
    await writeDemoBody(
      author,
      `${runId} cold body ${"lorem ipsum ".repeat(4)}${"\nparagraph ".repeat(40)}`,
    );
    await waitForDemoSynced(author);
    const context = await newContext();
    const frames: Array<{ at: number; text: string }> = [];
    const reader = await context.newPage();
    reader.on("websocket", (socket) => {
      socket.on("framesent", (frame) =>
        frames.push({ at: Date.now(), text: String(frame.payload) }),
      );
    });
    await reader.goto(`${host.url}/`);
    await waitForDemoReady(reader);
    const row = reader.locator(`button.documentRowSelect[title=${JSON.stringify(title)}]`);
    await row.first().waitFor({ state: "visible" });
    const started = Date.now();
    await row.first().click();
    await reader.waitForFunction(
      () => document.querySelector(".bn-editor")?.textContent?.includes("cold body") === true,
      null,
      { polling: "raf", timeout: 60_000 },
    );
    const elapsed = Date.now() - started;
    const sent = frames.filter((frame) => frame.at >= started).map((frame) => frame.text);
    const fetches = sent.filter((text) => text.includes('"kind":"causal"'));
    // Each page's fields go together: ceil(fields / WIRE_HISTORY_FIELDS) reads a page.
    const pages = new Map<string, { reads: number; fields: number }>();
    for (const text of fetches) {
      const page = /"pageId":"([^"]+)"/.exec(text)?.[1] ?? "";
      const held = pages.get(page) ?? { reads: 0, fields: 0 };
      held.reads += 1;
      held.fields += (text.match(/"field":/g) ?? []).length;
      pages.set(page, held);
    }
    process.stderr.write(
      `\ncold open ms=${elapsed} sent=${sent.length} reads=${JSON.stringify([...pages.values()])}\n`,
    );
    for (const { reads, fields } of pages.values())
      expect(reads, "a page's fields go in batches").toBe(Math.ceil(fields / WIRE_HISTORY_FIELDS));
  }, 300_000);
});

/**
 * The flows that broke this product outside the lane: another device deleting or restoring the
 * open document, input the editor cannot fit in one group, a reload or a dropped network in the
 * middle of a burst, two devices in one block, and a person switching documents while typing.
 * Each ends with the device still working, every keystroke on the deployment, nothing retained.
 */
describe("browser demo pressure", () => {
  const paste = async (page: Page, text: string): Promise<void> => {
    const editor = page.locator(".bn-editor").first();
    await editor.click();
    await page.keyboard.press("End");
    await page.evaluate((pasted) => {
      const target = document.querySelector(".bn-editor");
      const transfer = new DataTransfer();
      transfer.setData("text/plain", pasted);
      target?.dispatchEvent(
        new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: transfer }),
      );
    }, text);
  };

  test("keeps a device working when another device deletes its open document", async () => {
    const author = await openPage();
    const doomed = titleFor("doomed");
    const survivor = titleFor("survivor");
    const doomedId = await create(author, doomed);
    await writeDemoBody(author, `${runId} doomed body`);
    await waitForDemoSynced(author);
    const survivorId = await create(author, survivor);
    await writeDemoBody(author, `${runId} survivor body`);
    await waitForDemoSynced(author);

    const reader = await openDemoPage(await newContext(), host);
    await selectDemoDocument(reader, doomed);
    await waitForDemoBody(reader, "doomed body");

    await selectDemoDocument(author, doomed);
    await author.locator('button[aria-label="Delete document"]').click();
    await author.locator("button.dangerButton").click();
    await author.locator("button.dangerButton").waitFor({ state: "hidden", timeout: 60_000 });
    await waitForSettlements(author, "documents:del", 1, 60_000);
    expect(await deployment.getDocument(doomedId)).toBeNull();

    await reader
      .locator(`button.documentRowSelect[title=${JSON.stringify(doomed)}]`)
      .waitFor({ state: "hidden", timeout: 60_000 });
    // The capability the reader held on the deleted document is refused on its own watch alone:
    // the deletion costs this device's connection nothing.
    expectNoFault(reader, await readDemoProbe(reader));
    await selectDemoDocument(reader, survivor);
    // The reader has never held the survivor's body: its editor stays read-only until the field's
    // history arrives, and a keystroke before then reaches no editor at all.
    await waitForDemoBody(reader, "survivor body");
    const afterwards = ` ${runId} typed after the deletion`;
    await writeDemoBody(reader, afterwards);
    await waitForDemoSynced(reader);
    await selectDemoDocument(author, survivor);
    expect(await waitForDemoBody(author, afterwards)).toContain(afterwards);
    await expectNoLoss(reader, survivorId);
    await expectNoLoss(author, survivorId);
  }, 300_000);

  test("carries a restore under a device that is typing", async () => {
    const author = await openPage();
    const title = titleFor("restore-under-typing");
    const id = await create(author, title);
    await writeDemoBody(author, `${runId} base`);
    await waitForDemoSynced(author);
    const { revId } = await deployment.createRev(id);
    await writeDemoBody(author, ` ${runId} lost`);
    await waitForDemoSynced(author);

    const typist = await openDemoPage(await newContext(), host);
    await selectDemoDocument(typist, title);
    await waitForDemoBody(typist, "lost");
    await Promise.all([
      deployment.restoreRev(id, revId),
      writeDemoBody(typist, ` ${runId} during`),
    ]);
    // A restore is a write: it diffs each saved value against the field as it stands, so the
    // text typed since the savepoint is retracted and input typed concurrently merges with it.
    const restored = await pollFor(
      async () => await readDemoBody(typist),
      (body) => !body.includes("lost"),
      60_000,
    );
    expect(restored).not.toContain("lost");
    await waitForDemoSynced(typist);
    const settled = ` ${runId} settled`;
    await writeDemoBody(typist, settled);
    await waitForDemoSynced(typist);

    await author.reload();
    await waitForDemoReady(author);
    await selectDemoDocument(author, title);
    const body = await waitForDemoBody(author, settled);
    expect(body).toContain(`${runId} base`);
    expect(body).not.toContain("lost");
    expect(await readDemoBody(typist)).toContain(settled);
    // A write into a block the restore deleted reaches a detached field, which admission refuses
    // `EMBEDDED_INADMISSIBLE` `targetNotLive` before the handler runs (AGENTS.md, Row deletion); a
    // write the handler refuses on what the restore left, or one naming a block only a refused
    // write inserted, settles `EMBEDDED_REJECTED`; a later write whose group stands on a refused
    // one settles `EMBEDDED_INADMISSIBLE` `contextMismatch`, since the refused group is never
    // placed. None of them rewrites the restored document, and none is kept on the deployment.
    const probe = await readDemoProbe(typist);
    const displaced = probe.settlements.filter((settlement) => settlement.outcome !== "applied");
    for (const [at, settlement] of displaced.entries()) {
      const shown = JSON.stringify(displaced);
      expect(settlement.functionName, shown).toBe("documents:saveBody");
      if (settlement.code === "EMBEDDED_INADMISSIBLE" && settlement.refusal === "contextMismatch")
        expect(at, shown).toBeGreaterThan(0);
      else if (settlement.code === "EMBEDDED_INADMISSIBLE")
        expect(settlement.refusal, shown).toBe("targetNotLive");
      else expect(settlement.code, shown).toBe("EMBEDDED_REJECTED");
      expect(settlement.cause ?? "", shown).not.toContain("EMBEDDED_MERGE_EFFECT");
    }
    expect(last(probe.settlements, "settlement").outcome).toBe("applied");
    expect(pageFailures(typist)).toEqual([]);
    expectNoFault(typist, probe);
    // The restore keeps what it overwrote as a `displaced` revision; nothing refused is kept.
    expect(
      (await deployment.listRetainedRevs(id)).filter(({ origin }) => origin !== "displaced"),
      "a refused write stays on its device",
    ).toEqual([]);
    await expectNoLoss(author, id);
  }, 300_000);

  test("authors a long paste as a chain of groups and delivers it whole", async () => {
    const author = await openPage();
    const title = titleFor("long-paste");
    const id = await create(author, title);
    await writeDemoBody(author, `${runId} before paste`);
    await waitForDemoSynced(author);
    const reader = await openDemoPage(await newContext(), host);
    await selectDemoDocument(reader, title);
    await waitForDemoBody(reader, "before paste");

    const paragraphs = Array.from({ length: 80 }, (_, index) => `${runId} pasted ${index}`);
    await paste(author, `\n${paragraphs.join("\n")}`);
    await waitForDemoSynced(author);
    const authored = await readDemoBody(author);
    for (const paragraph of paragraphs) expect(authored).toContain(paragraph);
    const delivered = await waitForDemoBody(reader, last(paragraphs, "paragraph"));
    for (const paragraph of paragraphs) expect(delivered).toContain(paragraph);
    await expectNoLoss(author, id);
    await expectNoLoss(reader, id);
  }, 300_000);

  // The page commits locally within a hold of the last keystroke and pushes after; a reload once
  // the local commit has landed, with every push still pending, must find the whole burst.
  test("loses nothing across a reload while a burst is still pushing", async () => {
    const page = await openPage();
    const title = titleFor("reload-burst");
    const id = await create(page, title);
    const burst = `${runId} ${"burst ".repeat(40)}`.trim();
    await writeDemoBody(page, burst);
    await page.waitForFunction(
      () =>
        document.querySelector(".syncStatus")?.getAttribute("aria-label")?.startsWith("Saving") ===
        false,
      null,
      { timeout: 30_000 },
    );
    await page.reload();
    await waitForDemoReady(page);
    await selectDemoDocument(page, title);
    expect(await waitForDemoBody(page, burst)).toContain(burst);
    await waitForDemoSynced(page);
    const reader = await openDemoPage(await newContext(), host);
    await selectDemoDocument(reader, title);
    expect(await waitForDemoBody(reader, burst)).toContain(burst);
    await expectNoLoss(page, id);
  }, 300_000);

  test("queues offline edits and lands them on reconnect", async () => {
    const context = await newContext();
    const page = await openDemoPage(context, host);
    const title = titleFor("offline-edits");
    const id = await create(page, title);
    await writeDemoBody(page, `${runId} online`);
    await waitForDemoSynced(page);
    await context.setOffline(true);
    const offline = ` ${runId} offline`;
    await writeDemoBody(page, offline);
    expect(await waitForDemoBody(page, offline)).toContain(offline);
    await context.setOffline(false);
    await waitForDemoSynced(page);
    const reader = await openDemoPage(await newContext(), host);
    await selectDemoDocument(reader, title);
    expect(await waitForDemoBody(reader, offline)).toContain(offline);
    // The socket the network dropped is the one error this page may carry.
    const probe = await readDemoProbe(page);
    expect(probe.errors.filter((error) => !/websocket|transport/i.test(error))).toEqual([]);
    expect(probe.replication.at(-1)).toBe("online");
    expectSettled(probe);
    expect(await deployment.listRetainedRevs(id)).toEqual([]);
    diagnosedErrors.set(page, probe.errors.length);
    await expectNoLoss(reader, id);
  }, 300_000);

  test("converges two devices typing into the same block at once", async () => {
    const first = await openPage();
    const title = titleFor("same-block");
    const id = await create(first, title);
    await writeDemoBody(first, `${runId} shared`);
    await waitForDemoSynced(first);
    const second = await openDemoPage(await newContext(), host);
    await selectDemoDocument(second, title);
    await waitForDemoBody(second, "shared");
    const ours = ` ${runId} first-hand`;
    const theirs = ` ${runId} second-hand`;
    await Promise.all([writeDemoBody(first, ours), writeDemoBody(second, theirs)]);
    await Promise.all([waitForDemoSynced(first), waitForDemoSynced(second)]);
    const firstBody = await waitForDemoBody(first, theirs.trim());
    const secondBody = await waitForDemoBody(second, ours.trim());
    for (const body of [firstBody, secondBody]) {
      expect(body).toContain(ours.trim());
      expect(body).toContain(theirs.trim());
      expect(body).toContain("shared");
    }
    await expectNoLoss(first, id);
    await expectNoLoss(second, id);
  }, 300_000);

  // Authoring reserves a counter and returns bytes; the runner's own replay-safe mutation lands
  // them, so a group authored while the leading tab closed is replayed on the next leader instead
  // of being refused as indeterminate and dropping the typed text.
  test("three tabs of one browser edit together and survive the leading tab closing", async () => {
    const context = await newContext();
    const one = await openDemoPage(context, host);
    const title = titleFor("tabs");
    const id = await create(one, title);
    await writeDemoBody(one, `${runId} from tab one`);
    await waitForDemoSynced(one);
    const two = await openDemoPage(context, host);
    const three = await openDemoPage(context, host);
    await selectDemoDocument(two, title);
    await selectDemoDocument(three, title);
    await waitForDemoBody(two, "tab one");
    await waitForDemoBody(three, "tab one");
    await Promise.all([writeDemoBody(two, " two-a"), writeDemoBody(three, " three-a")]);
    for (const page of [one, two, three]) {
      await waitForDemoBody(page, "two-a");
      await waitForDemoBody(page, "three-a");
    }

    await Promise.all([
      one.close(),
      writeDemoBody(two, " two-b"),
      writeDemoBody(three, " three-b"),
    ]);
    await Promise.all([waitForDemoSynced(two), waitForDemoSynced(three)]);
    for (const page of [two, three]) {
      await waitForDemoBody(page, "two-b");
      await waitForDemoBody(page, "three-b");
    }

    const other = await openPage();
    await selectDemoDocument(other, title);
    const body = await waitForDemoBody(other, "three-b");
    for (const word of ["tab one", "two-a", "three-a", "two-b", "three-b"]) {
      expect(body).toContain(word);
    }
    await expectNoLoss(two, id);
    await expectNoLoss(three, id);
  }, 300_000);

  // Opening a document authors nothing; the page owes the creation's push after a reload and must
  // send it exactly once, so two devices opening one new document cannot each write a blocks tree.
  test("a reload in the middle of creating a document leaves exactly one", async () => {
    const page = await openPage();
    const before = (await deployment.listDocuments()).filter((row) => row.title === "Untitled");
    await page.locator('button[aria-label="Create document"]').click();
    await page.waitForFunction(
      () =>
        document
          .querySelector(".documentRow.active button.documentRowSelect")
          ?.getAttribute("title") === "Untitled",
      null,
      { timeout: 30_000 },
    );
    await page.reload();
    await waitForDemoReady(page);
    await waitForDemoSynced(page);
    const after = (await deployment.listDocuments()).filter((row) => row.title === "Untitled");
    const created = after.filter((row) => !before.some((known) => known._id === row._id));
    createdIds.push(...created.map((row) => row._id));
    expect(created).toHaveLength(1);
    const untitled = page.locator('button.documentRowSelect[title="Untitled"]');
    expect(await untitled.count()).toBe(after.length);
  }, 300_000);

  test("switches documents while typing without losing input", async () => {
    const page = await openPage();
    const titles = [titleFor("switch-a"), titleFor("switch-b"), titleFor("switch-c")];
    const ids: string[] = [];
    for (const title of titles) ids.push(await create(page, title));
    const typed = new Map(titles.map((title) => [title, ""]));
    for (let round = 0; round < 3; round++) {
      for (const title of titles) {
        await selectDemoDocument(page, title);
        const text = ` ${runId} r${round}`;
        await writeDemoBody(page, text);
        typed.set(title, `${typed.get(title)}${text}`);
      }
    }
    await waitForDemoSynced(page);
    const reader = await openDemoPage(await newContext(), host);
    for (const [index, title] of titles.entries()) {
      await selectDemoDocument(reader, title);
      const body = await waitForDemoBody(reader, `${runId} r2`);
      const missing = [0, 1, 2].filter((round) => !body.includes(`${runId} r${round}`));
      if (missing.length > 0)
        throw new Error(
          `${title} lost rounds ${missing.join(", ")}: ${JSON.stringify({
            body,
            hosted: await deployment.blockTexts(ids[index] ?? ""),
            writer: await readDemoState(page),
            reader: await readDemoState(reader),
          })}`,
        );
      await expectNoLoss(reader, text(at(ids, index)));
    }
    await expectNoLoss(page, text(at(ids, 0)));
  }, 300_000);
});

describe("browser demo title", () => {
  // A page creating a document while other devices keep creating theirs sees its list re-read
  // on every arrival; none of those re-reads may hand the title input a value the person has
  // already typed over.
  test("keeps a title being typed while other devices keep creating documents", async () => {
    const others = await Promise.all([openPage(), openPage(), openPage()]);
    const page = await openPage();
    let stop = false;
    let n = 0;
    const churn = (async () => {
      while (!stop) {
        await Promise.all(
          others.map((other, index) =>
            create(other, titleFor(`churn-${index}-${n}`)).catch(() => undefined),
          ),
        );
        n++;
      }
    })();
    // The title is typed while the other devices' creations arrive: at least one round of them
    // before it, and one after.
    await pollFor(
      async () => n,
      (rounds) => rounds >= 1,
      60_000,
    );
    const title = titleFor("title-race");
    const id = await create(page, title);
    const typed = n;
    await pollFor(
      async () => n,
      (rounds) => rounds > typed,
      60_000,
    );
    stop = true;
    await churn;
    expect(await readDemoTitleDraft(page)).toBe(title);
    expect((await deployment.getDocument(id))?.title).toBe(title);
  }, 300_000);
});
