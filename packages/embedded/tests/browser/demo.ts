/**
 * End-to-end durability coverage for the real browser demo against the real workspace deployment.
 *
 * @remarks
 * Every assertion here is about whether a user's characters are still there afterwards. The lane
 * reads the deployment over HTTP and the demo client's own public settlement channel; it never
 * asserts that a pixel appeared, because every bug it exists to catch rendered perfectly while the
 * data went missing. A retained revision is the durable shape of that loss and fails the test.
 *
 * The lane is deliberately non-destructive against the shared application deployment: it creates
 * only rows carrying its own run marker and removes exactly those rows afterwards.
 */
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
  readDemoTitleDraft,
  requireDemoDeployment,
  selectDemoDocument,
  startDemoBrowser,
  startDemoHost,
  waitForBodyText,
  waitForDemoReady,
  waitForDurableBody,
  waitForDurableTitle,
  waitForSettlements,
  writeDemoBody,
  writeDemoTitle,
  openDemoPage,
  type DemoHost,
  type DemoProbe,
  type DemoSettlement,
  type DemoWitnessRecord,
} from "./harness/demo.js";
import { demoLaneContext } from "../testkit/demo.js";
import { read as readWallTime } from "../testkit/time.js";
import { getTimerTime } from "../../src/lib/time.js";

const lane = demoLaneContext();
const deployment = requireDemoDeployment();
const runId = `e2e${readWallTime().toString(36)}`;
const createdIds: string[] = [];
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
  for (const context of openContexts.splice(0)) await context.close();
});

afterAll(async () => {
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
  expect(settlements.flatMap((settlement) => settlement.retainedRevisions ?? [])).toEqual([]);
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
  test("keeps a body typed right up to a reload", async () => {
    const title = titleFor("reload");
    const page = await openPage();
    const id = await create(page, title);
    const sentence = "A body typed and then immediately reloaded.";

    await writeDemoBody(page, sentence);
    const beforeReload = await readDemoProbe(page);
    await page.reload();
    await waitForDemoReady(page);
    await selectDemoDocument(page, title);

    expect(await waitForBodyText(page, sentence)).toContain(sentence);
    expect((await waitForDurableBody(deployment, id)).empty).toBe(false);
    expectSettled(beforeReload);
    await expectNoLoss(page, id);
  }, 240_000);

  test("keeps a body typed right up to a tab close", async () => {
    const context = await newContext();
    const title = titleFor("tabclose");
    const page = await openDemoPage(context, host);
    const id = await create(page, title);

    await writeDemoBody(page, "Typed before the close. ");
    await waitForDurableBody(deployment, id);

    // A reload keeps the tab; this kills it, which is the shape a person's close has and the only
    // one that leaves no turn of the event loop after the last keystroke. Nothing is waited for
    // between the two lines on purpose: the question is whether the characters were durable when
    // the tab died, not whether they became durable while the test was being polite.
    const marker = "Typed as the tab closed.";
    await writeDemoBody(page, marker);
    await page.close();

    // The successor shares the context, so it opens the same origin's store. It cannot have got
    // these characters from the deployment: a device that did not author a body never materializes
    // one, so text visible here came from local durable storage and nowhere else.
    const reopened = await openDemoPage(context, host);
    await selectDemoDocument(reopened, title);

    expect(await waitForBodyText(reopened, marker)).toContain(marker);
    await expectNoLoss(reopened, id);
  }, 300_000);

  test("lands every keystroke of a multi-character title", async () => {
    const page = await openPage();
    const id = await create(page, titleFor("title"));
    const retitled = `${runId} Meridian quarterly ledger`;

    await writeDemoTitle(page, retitled);

    expect(await readDemoTitleDraft(page)).toBe(retitled);
    expect(await waitForDurableTitle(deployment, id, retitled)).toBe(retitled);
    await expectNoLoss(page, id);
  }, 240_000);

  test("accepts a second structural body write", async () => {
    const page = await openPage();
    const id = await create(page, titleFor("second"));

    await writeDemoBody(page, "First structural write. ");
    await waitForSettlements(page, "documents:bodyApply", 1);
    const first = await waitForDurableBody(deployment, id);

    await writeDemoBody(page, "Second structural write.");
    const settlements = await waitForSettlements(page, "documents:bodyApply", 2);

    expect(settlements.length).toBeGreaterThanOrEqual(2);
    expect(settlements.map((settlement) => settlement.outcome)).toEqual(
      settlements.map(() => "applied"),
    );
    expect(await waitForBodyText(page, "Second structural write.")).toContain(
      "First structural write. Second structural write.",
    );
    const second = await pollUntil(
      () => deployment.getBody(id),
      (field) => field.digest !== first.digest,
    );
    expect(second.digest).not.toBe(first.digest);
    await expectNoLoss(page, id);
  }, 240_000);

  test("settles every push applied and archives nothing", async () => {
    const page = await openPage();
    const title = titleFor("settle");
    const id = await create(page, title);

    for (const line of ["Alpha line. ", "Beta line. ", "Gamma line."]) {
      await writeDemoBody(page, line);
      await page.waitForTimeout(400);
    }
    const retitled = `${runId} settled ledger`;
    await writeDemoTitle(page, retitled);

    expect(await waitForDurableTitle(deployment, id, retitled)).toBe(retitled);
    await waitForSettlements(page, "documents:bodyApply", 2);
    const probe = await readDemoProbe(page);
    expect(probe.settlements.length).toBeGreaterThan(0);
    expectSettled(probe);
    await expectNoLoss(page, id);
  }, 240_000);

  test("converges two clients on title and body", async () => {
    const title = titleFor("converge");
    const writer = await openPage();
    const id = await create(writer, title);
    await writeDemoBody(writer, "Written by the first client. ");
    await waitForDurableBody(deployment, id);

    const reader = await openPage();
    await selectDemoDocument(reader, title);
    expect(await waitForBodyText(reader, "Written by the first client.")).toContain(
      "Written by the first client.",
    );

    await writeDemoBody(reader, "Appended by the second client.");
    const shared = "Written by the first client. Appended by the second client.";
    expect(await waitForBodyText(reader, shared)).toContain(shared);
    expect(await waitForBodyText(writer, shared)).toContain(shared);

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

  test("keeps writing after a runtime restart takes over the store", async () => {
    const context = await newContext();
    const title = titleFor("restart");
    const leader = await openDemoPage(context, host);
    const id = await create(leader, title);
    const successor = await openDemoPage(context, host);

    const marker = "Typed before the restart.";
    const opened = await waitForDurableBody(deployment, id);
    await writeDemoBody(leader, marker);
    // Closing a Playwright page destroys the tab rather than unloading it, so the leader gets no
    // chance to drain what it is still holding: the demo coalesces editor commits over a typing
    // pause, and a commit only becomes a `documents:bodyApply` the store has after a round trip
    // this kill pre-empts. Text still inside either window is gone with the tab and no successor
    // can recover it, so the takeover is only observable against a write already made durable.
    const typed = await pollUntil(
      () => deployment.getBody(id),
      (field) => field.digest !== opened.digest,
    );
    expect(typed.digest).not.toBe(opened.digest);
    await leader.close();

    await selectDemoDocument(successor, title);
    expect(await waitForBodyText(successor, marker)).toContain(marker);

    await writeDemoBody(successor, " Typed after the restart.");
    const settlements = await waitForSettlements(successor, "documents:bodyApply", 1);
    expect(settlements.at(-1)?.outcome).toBe("applied");
    expect(await waitForBodyText(successor, "Typed after the restart.")).toContain(
      `${marker} Typed after the restart.`,
    );
    await expectNoLoss(successor, id);
  }, 300_000);

  test("keeps a fully deleted title empty", async () => {
    const page = await openPage();
    const id = await create(page, titleFor("cleared"));

    await clearDemoTitle(page);

    expect(await readDemoTitleDraft(page)).toBe("");
    expect(await waitForDurableTitle(deployment, id, "")).toBe("");
    await page.waitForTimeout(3_000);
    expect((await deployment.getDocument(id))?.title).toBe("");
    expect(await readDemoTitleDraft(page)).toBe("");
    await expectNoLoss(page, id);
  }, 240_000);
});

function titleFor(scope: string): string {
  return `${runId} ${scope}`;
}

async function newContext(): Promise<BrowserContext> {
  const context = await browser.newContext();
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

/** Every terminal settlement this page load saw must be `applied` and must archive nothing. */
function expectSettled(probe: DemoProbe): void {
  const failed = probe.settlements.filter((settlement) => settlement.outcome !== "applied");
  expect(failed).toEqual([]);
  const archived = probe.settlements.flatMap((settlement) => settlement.retainedRevisions ?? []);
  expect(archived).toEqual([]);
}

/**
 * The whole-lane data-loss gate: every assertion here is a user's characters going missing.
 *
 * A second client instance in one page load is the duplicate runtime boot that stranded in-memory
 * CRDT state; a retained revision on the deployment is a user edit the server archived instead of
 * applying. Neither is recoverable by retrying, so both fail here rather than being tolerated.
 *
 * A connection error is not one of these. It is diagnosed by {@link expectNoFault}, because an
 * error observed and text lost are different findings and answering the second with evidence for
 * the first is how a transient blip comes to read as a data-loss failure.
 */
async function expectNoLoss(target: Page, id: string): Promise<void> {
  const probe = await readDemoProbe(target);
  const retained = await deployment.listRetainedRevs(id);
  witness({ kind: "probe", ...probe, failures: pageFailures(target) });
  witness({ kind: "retained", id, retained });
  expectSettled(probe);
  expect(probe.clients).toBe(1);
  expect(pageFailures(target)).toEqual([]);
  expect(retained).toEqual([]);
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

async function pollUntil<T>(read: () => Promise<T>, done: (value: T) => boolean): Promise<T> {
  const deadline = getTimerTime() + 45_000;
  let value = await read();
  while (!done(value) && getTimerTime() < deadline) {
    await new Promise((wake) => setTimeout(wake, 400));
    value = await read();
  }
  return value;
}
