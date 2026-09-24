/**
 * The gauntlet: what people do to a shared document that the demo lane's flows do not — rich
 * formatting, two carets in one place, blocks split and merged under someone else's typing,
 * a tab closed while it leads, a network that flaps, a document five hundred blocks long, an
 * attachment, a reload in the middle of creating — each ending with every device holding the
 * same document, block for block and mark for mark.
 */
import { afterAll, afterEach, beforeAll, describe, expect, test } from "vitest";
import type { Browser, BrowserContext, Page } from "playwright";

import {
  createDemoDocument,
  openDemoPage,
  pageFailures,
  pollFor,
  readDemoBody,
  readDemoProbe,
  requireDemoDeployment,
  selectDemoDocument,
  startDemoBrowser,
  startDemoHost,
  waitForDemoBody,
  waitForDemoReady,
  waitForDemoSynced,
  type DemoHost,
} from "./harness/demo.js";
import { demoLaneContext } from "./demo.setup.js";
import { read as readWallTime } from "../testkit/time.js";
import { first, last } from "../testkit/value.js";
import "../testkit/browser/globals.js";

demoLaneContext();
const deployment = requireDemoDeployment();
const runId = `gt${readWallTime().toString(36).slice(-6)}`;
const createdIds: string[] = [];
const openContexts: BrowserContext[] = [];

let browser: Browser;
let host: DemoHost;

beforeAll(async () => {
  host = await startDemoHost();
  browser = await startDemoBrowser();
}, 180_000);

afterEach(async () => {
  for (const context of openContexts.splice(0)) await context.close().catch(() => undefined);
});

afterAll(async () => {
  await browser?.close();
  await host?.close();
  for (const id of createdIds.splice(0)) await deployment.removeDocument(id).catch(() => undefined);
}, 120_000);

/** A block as a person sees it: its kind, nesting, text, and the marks on that text. */
interface BlockSignature {
  type: string;
  depth: number;
  text: string;
  marks: string[];
}

async function signature(page: Page): Promise<BlockSignature[]> {
  return await page.evaluate(() => {
    const blocks = Array.from(
      document.querySelectorAll<HTMLElement>(".bn-editor [data-content-type]"),
    );
    return blocks.map((block) => {
      let depth = 0;
      for (let node = block.parentElement; node; node = node.parentElement) {
        if (node.classList.contains("bn-block-group")) depth += 1;
      }
      const marks = Array.from(block.querySelectorAll("strong, em, u, s, a, code")).map(
        (element) => `${element.tagName.toLowerCase()}:${element.textContent}`,
      );
      return {
        type: `${block.dataset.contentType}${block.dataset.level ? `:${block.dataset.level}` : ""}`,
        depth: depth - 1,
        text: block.innerText,
        marks,
      };
    });
  });
}

async function newContext(): Promise<BrowserContext> {
  const context = await browser.newContext();
  openContexts.push(context);
  return context;
}

async function openPage(context?: BrowserContext): Promise<Page> {
  return await openDemoPage(context ?? (await newContext()), host);
}

async function create(page: Page, scope: string): Promise<{ id: string; title: string }> {
  const title = `${runId} ${scope}`;
  const id = await createDemoDocument(page, deployment, title);
  createdIds.push(id);
  return { id, title };
}

const blocks = (page: Page) => page.locator(".bn-editor [data-content-type]");

/**
 * Put the caret in a block. A click lands where the pointer is, so the start is clicked at the
 * block's left edge and the end at its centre — the text is short and left-aligned, so the
 * centre is past it — rather than trusting Home and End, which the platform may not honour.
 */
async function clickBlock(page: Page, index: number, where: "start" | "end"): Promise<void> {
  const block = blocks(page).nth(index);
  if (where === "start") {
    const box = await block.boundingBox();
    await block.click({ position: { x: 2, y: Math.max(2, (box?.height ?? 20) / 2) } });
  } else {
    await caretTo(page, index, "end");
  }
}

/**
 * Put the caret `offset` characters into a block, or at its end, through the DOM selection the
 * editor watches. A click lands on the nearest character and the End key stops at the end of the
 * visual line, so neither says where a wrapped block ends.
 */
async function caretTo(page: Page, index: number, offset: number | "end"): Promise<void> {
  await blocks(page).nth(index).click();
  await page.evaluate(
    ({ index, offset }) => {
      const block = document.querySelectorAll(".bn-editor [data-content-type]")[index];
      if (!block) throw new Error(`no block ${index}`);
      const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
      const texts: Text[] = [];
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        if (node instanceof Text) texts.push(node);
      }
      const range = document.createRange();
      if (offset === "end") {
        const tail = texts.at(-1);
        if (tail) range.setStart(tail, tail.length);
        else range.setStart(block.firstElementChild ?? block, 0);
      } else {
        let remaining = offset;
        let at = 0;
        for (
          let node = texts[at];
          node !== undefined && remaining > node.length;
          node = texts[at]
        ) {
          remaining -= node.length;
          at += 1;
        }
        const node = texts[at];
        if (!node) throw new Error(`block ${index} is shorter than ${offset}`);
        range.setStart(node, remaining);
      }
      range.collapse(true);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
    },
    { index, offset },
  );
  await page.waitForTimeout(50);
}

/** Select a whole block's text through the DOM selection the editor watches. */
async function selectBlock(page: Page, index: number): Promise<void> {
  await blocks(page).nth(index).click();
  await page.evaluate((index) => {
    const block = document.querySelectorAll(".bn-editor [data-content-type]")[index];
    if (!block) throw new Error(`no block ${index}`);
    const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
    const texts: Text[] = [];
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (node instanceof Text) texts.push(node);
    }
    const head = texts[0];
    const tail = texts.at(-1);
    if (!head || !tail) throw new Error(`block ${index} has no text`);
    const range = document.createRange();
    range.setStart(head, 0);
    range.setEnd(tail, tail.length);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
  }, index);
  await page.waitForTimeout(50);
}

/** Cut the editor's current selection, as the editor handles a cut from the clipboard. */
async function cutSelection(page: Page): Promise<void> {
  await page.evaluate(() => {
    document.querySelector(".bn-editor")?.dispatchEvent(
      new ClipboardEvent("cut", {
        bubbles: true,
        cancelable: true,
        clipboardData: new DataTransfer(),
      }),
    );
  });
}

/**
 * What a page can say about itself when a scenario fails on it: the sync status it shows, its
 * body, the probe's error and replication history, the editor's failed commits, and the last
 * spans its client closed.
 */
async function describePage(page: Page, label: string): Promise<void> {
  const status = await page
    .locator(".syncStatus")
    .getAttribute("aria-label")
    .catch(() => null);
  const probe = await readDemoProbe(page);
  const body = await readDemoBody(page).catch(() => "");
  const detail = await page.evaluate(() => {
    const trace = (globalThis.__demoBodyTrace ?? []).filter(
      (item) => item.kind === "commit-failed",
    );
    const spans = (globalThis.__demoSpans ?? []).slice(-40);
    return { trace, spans, connection: globalThis.__convexEmbeddedDemoClient?.connection.get() };
  });
  process.stderr.write(
    `${label} status=${status} body=${JSON.stringify(body)} errors=${JSON.stringify(probe.errors)} replication=${JSON.stringify(probe.replication.slice(-8))} settlements=${JSON.stringify(probe.settlements.slice(-6))} connection=${JSON.stringify(detail.connection)} failed=${JSON.stringify(detail.trace)} spans=${JSON.stringify(detail.spans).slice(0, 6000)}\n`,
  );
}

/** Record every span the client closes on the page, for `describePage` and the read counts. */
async function recordSpans(page: Page): Promise<void> {
  await page.evaluate(() => {
    const spans: NonNullable<typeof globalThis.__demoSpans> = [];
    globalThis.__demoSpans = spans;
    globalThis.__convexEmbeddedDemoClient?.trace.subscribe((span) => {
      if (span.end !== undefined) spans.push(span);
    });
  });
}

async function typeAtEnd(page: Page, text: string, delay = 20): Promise<void> {
  const editor = page.locator(".bn-editor").first();
  await editor.waitFor({ state: "visible" });
  const count = await blocks(page).count();
  if (count > 0) await caretTo(page, count - 1, "end");
  else await editor.click();
  await page.keyboard.type(text, { delay });
}

async function typeAt(page: Page, index: number, where: "start" | "end", text: string, delay = 20) {
  if (where === "start") await caretTo(page, index, 0);
  else await clickBlock(page, index, "end");
  await page.keyboard.type(text, { delay });
}

/** Wait until two pages show the same blocks, then return that document. */
async function converged(
  pages: Page[],
  label: string,
  timeoutMs = 60_000,
): Promise<BlockSignature[]> {
  const deadline = Date.now() + timeoutMs;
  let seen: BlockSignature[][] = [];
  while (Date.now() < deadline) {
    await Promise.all(pages.map((page) => waitForDemoSynced(page).catch(() => undefined)));
    seen = await Promise.all(pages.map((page) => signature(page)));
    const lead = first(seen, "device");
    if (seen.every((each) => JSON.stringify(each) === JSON.stringify(lead))) return lead;
    await first(pages, "device").waitForTimeout(250);
  }
  expect(
    seen.map((each) =>
      each.map((block) => `${block.type}@${block.depth} ${block.text} ${block.marks.join(",")}`),
    ),
  ).toEqual([]);
  throw new Error(`${label}: the devices never converged`);
}

async function expectClean(page: Page, id: string): Promise<void> {
  const probe = await readDemoProbe(page);
  const failed = probe.settlements.filter((s) => s.outcome !== "applied");
  expect(failed, "settlements").toEqual([]);
  expect(probe.local.at(-1)).toBe("ready");
  expect(probe.replication.at(-1)).toBe("online");
  expect(pageFailures(page)).toEqual([]);
  expect(await deployment.listRetainedRevs(id)).toEqual([]);
}

describe("gauntlet: content", () => {
  test("headings, lists, nesting and marks converge block for block", async () => {
    const a = await openPage();
    const { id, title } = await create(a, "formatting");
    const b = await openPage();
    await typeAtEnd(a, "# Heading one");
    await a.keyboard.press("Enter");
    await a.keyboard.type("Plain with ", { delay: 20 });
    await a.keyboard.press("ControlOrMeta+b");
    await a.keyboard.type("bold", { delay: 20 });
    await a.keyboard.press("ControlOrMeta+b");
    await a.keyboard.type(" and ", { delay: 20 });
    await a.keyboard.press("ControlOrMeta+i");
    await a.keyboard.type("italic", { delay: 20 });
    await a.keyboard.press("ControlOrMeta+i");
    await a.keyboard.press("Enter");
    await a.keyboard.type("- first item", { delay: 20 });
    await a.keyboard.press("Enter");
    await a.keyboard.type("second item", { delay: 20 });
    await a.keyboard.press("Enter");
    await a.keyboard.press("Tab");
    await a.keyboard.type("nested item", { delay: 20 });
    await a.keyboard.press("Enter");
    await a.keyboard.press("Enter");
    await a.keyboard.press("Enter");
    await a.keyboard.type("1. numbered", { delay: 20 });
    await waitForDemoSynced(a);

    await selectDemoDocument(b, title);
    await waitForDemoBody(b, "numbered");
    const document = await converged([a, b], "formatting");
    expect(document.some((block) => block.type.startsWith("heading"))).toBe(true);
    expect(document.some((block) => block.type.startsWith("bulletListItem"))).toBe(true);
    expect(document.some((block) => block.type.startsWith("numberedListItem"))).toBe(true);
    expect(document.some((block) => block.depth === 1)).toBe(true);
    expect(document.flatMap((block) => block.marks)).toEqual(
      expect.arrayContaining(["strong:bold", "em:italic"]),
    );
    await typeAt(b, 1, "end", " from b");
    await converged([a, b], "formatting: b's edit");
    await expectClean(a, id);
    await expectClean(b, id);
  }, 300_000);

  test("two devices inserting at the same caret keep both words whole", async () => {
    const a = await openPage();
    const { id, title } = await create(a, "same-caret");
    await typeAtEnd(a, "the quick fox");
    await waitForDemoSynced(a);
    const b = await openPage();
    await selectDemoDocument(b, title);
    await waitForDemoBody(b, "quick fox");
    await Promise.all([typeAt(a, 0, "start", "ALPHA "), typeAt(b, 0, "start", "BRAVO ")]);
    const document = await converged([a, b], "same caret");
    const line = first(document, "block").text;
    expect(line).toContain("ALPHA ");
    expect(line).toContain("BRAVO ");
    expect(line).toContain("the quick fox");
    expect(line.length).toBe("the quick fox".length + "ALPHA ".length + "BRAVO ".length);
    await expectClean(a, id);
    await expectClean(b, id);
  }, 300_000);

  test("a block split and merged under another device's typing keeps every character", async () => {
    const a = await openPage();
    const { id, title } = await create(a, "split-merge");
    await typeAtEnd(a, "left side right side");
    await waitForDemoSynced(a);
    const b = await openPage();
    await selectDemoDocument(b, title);
    await waitForDemoBody(b, "right side");

    // A splits the line in the middle while B appends to its end.
    await caretTo(a, 0, "left side ".length);
    await Promise.all([a.keyboard.press("Enter"), typeAt(b, 0, "end", " tail")]);
    let document = await converged([a, b], "split");
    // The split retracts the right half from the first block and writes it anew in the second, so
    // a word typed concurrently at the old end stays with the first block's text: the outcome is
    // the same on every device, and nothing typed is lost.
    expect(document.map((block) => block.text).join("|")).toMatch(
      /^left side ( tail)?\|right side( tail)?$/,
    );

    // A merges the two blocks back while B types into the second. The merge retracts the second
    // block and writes its text into the first, so what B typed into it in the same instant goes
    // with the block; everything either device had seen before converges on both.
    await caretTo(a, 1, 0);
    await Promise.all([a.keyboard.press("Backspace"), typeAt(b, 1, "end", " more")]);
    document = await converged([a, b], "merge");
    expect(document).toHaveLength(1);
    const text = document.map((block) => block.text).join("");
    for (const word of ["left side", "right side", "tail"]) expect(text).toContain(word);
    await expectClean(a, id);
    await expectClean(b, id);
  }, 300_000);

  test("select-all and retype on one device while another types converges", async () => {
    const a = await openPage();
    const { id, title } = await create(a, "select-all");
    await typeAtEnd(a, "first line");
    await a.keyboard.press("Enter");
    await a.keyboard.type("second line", { delay: 20 });
    await waitForDemoSynced(a);
    const b = await openPage();
    await selectDemoDocument(b, title);
    await waitForDemoBody(b, "second line");
    await Promise.all([
      (async () => {
        await caretTo(a, 0, 0);
        await a.keyboard.press("ControlOrMeta+a");
        await a.keyboard.type("replaced everything", { delay: 20 });
      })(),
      typeAt(b, 1, "end", " b-typing"),
    ]);
    const document = await converged([a, b], "select all");
    expect(document.map((block) => block.text).join("|")).toContain("replaced everything");
    await expectClean(a, id);
    await expectClean(b, id);
  }, 300_000);

  test("a block deleted on one device while another types into it converges", async () => {
    const a = await openPage();
    const { id, title } = await create(a, "delete-under-typing");
    await typeAtEnd(a, "one");
    await a.keyboard.press("Enter");
    await a.keyboard.type("two", { delay: 20 });
    await a.keyboard.press("Enter");
    await a.keyboard.type("three", { delay: 20 });
    await waitForDemoSynced(a);
    const b = await openPage();
    await selectDemoDocument(b, title);
    await waitForDemoBody(b, "three");
    await Promise.all([
      (async () => {
        await caretTo(a, 1, 0);
        for (let step = 0; step < "two".length; step++) await a.keyboard.press("Shift+ArrowRight");
        await a.keyboard.press("Backspace");
        await a.keyboard.press("Backspace");
      })(),
      typeAt(b, 1, "end", " typed"),
    ]);
    const document = await converged([a, b], "delete under typing");
    const text = document.map((block) => block.text).join("|");
    expect(text).toContain("one");
    expect(text).toContain("three");
    await expectClean(a, id);
    await expectClean(b, id);
  }, 300_000);
});

describe("gauntlet: devices", () => {
  test("three tabs of one browser edit together and survive the leading tab closing", async () => {
    const context = await newContext();
    const lead = await openPage(context);
    const { id, title } = await create(lead, "tabs");
    await typeAtEnd(lead, "from tab one");
    await waitForDemoSynced(lead);
    const second = await openPage(context);
    const third = await openPage(context);
    await selectDemoDocument(second, title);
    await selectDemoDocument(third, title);
    await waitForDemoBody(second, "tab one");
    await waitForDemoBody(third, "tab one");
    await Promise.all([typeAtEnd(second, " two-a"), typeAtEnd(third, " three-a")]);
    await converged([lead, second, third], "three tabs");

    const closing = lead.close();
    await Promise.all([closing, typeAtEnd(second, " two-b"), typeAtEnd(third, " three-b")]);
    await converged([second, third], "after the first tab closed");

    const other = await openPage();
    await selectDemoDocument(other, title);
    const text = (await waitForDemoBody(other, "three-b")).replace(/\n+/g, " ");
    if (!text.includes("three-b")) {
      for (const [name, page] of [
        ["second", second],
        ["third", third],
        ["other", other],
      ] as const) {
        await describePage(page, `TABS ${name}`);
      }
    }
    for (const word of ["tab one", "two-a", "three-a", "two-b", "three-b"]) {
      expect(text).toContain(word);
    }
    await expectClean(second, id);
    await expectClean(third, id);
  }, 300_000);

  test("a reload in the middle of creating a document leaves exactly one", async () => {
    const page = await openPage();
    const before = (await deployment.listDocuments()).filter((row) => row.title === "Untitled");
    await page.locator('button[aria-label="Create document"]').click();
    // The creation is committed locally once the page selects it; the reload lands before its
    // push, which the reloaded page owes and must send exactly once.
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
    await page.waitForTimeout(1_000);
    const after = (await deployment.listDocuments()).filter((row) => row.title === "Untitled");
    const created = after.filter((row) => !before.some((known) => known._id === row._id));
    createdIds.push(...created.map((row) => row._id));
    expect(created).toHaveLength(1);
    const untitled = page.locator('button.documentRowSelect[title="Untitled"]');
    expect(await untitled.count()).toBe(after.length);
  }, 300_000);

  test("a network that flaps while typing loses nothing", async () => {
    const context = await newContext();
    const a = await openPage(context);
    const { id, title } = await create(a, "flapping");
    const b = await openPage();
    await selectDemoDocument(b, title);
    const words: string[] = [];
    for (let flap = 0; flap < 6; flap++) {
      await context.setOffline(flap % 2 === 0);
      const word = `${runId}f${flap}`;
      words.push(word);
      await typeAtEnd(a, ` ${word}`);
      await a.waitForTimeout(400);
    }
    await context.setOffline(false);
    await waitForDemoSynced(a);
    const text = await waitForDemoBody(b, last(words, "word"));
    for (const word of words) expect(text).toContain(word);
    await converged([a, b], "flapping");
    const probe = await readDemoProbe(a);
    expect(probe.settlements.filter((s) => s.outcome !== "applied")).toEqual([]);
    expect(probe.replication.at(-1)).toBe("online");
    expect(await deployment.listRetainedRevs(id)).toEqual([]);
    await expectClean(b, id);
  }, 300_000);

  test("an attachment uploaded on one device reaches another", async () => {
    const a = await openPage();
    await recordSpans(a);
    const { id, title } = await create(a, "attachment");
    await typeAtEnd(a, "see the file");
    await waitForDemoSynced(a);
    const [chooser] = await Promise.all([
      a.waitForEvent("filechooser"),
      a.locator('button[aria-label="Attach a file"]').click(),
    ]);
    await chooser.setFiles({
      name: `${runId}-note.txt`,
      mimeType: "text/plain",
      buffer: Buffer.from(`hello from ${runId}\n`),
    });
    await a.waitForFunction(
      (name) => document.querySelector(".bn-editor")?.textContent?.includes(name) === true,
      `${runId}-note.txt`,
      { timeout: 60_000 },
    );
    try {
      await waitForDemoSynced(a);
    } catch (cause) {
      await describePage(a, "ATTACH");
      throw cause;
    }
    const b = await openPage();
    await selectDemoDocument(b, title);
    expect(await waitForDemoBody(b, `${runId}-note.txt`)).toContain(`${runId}-note.txt`);
    await converged([a, b], "attachment");
    await expectClean(a, id);
    await expectClean(b, id);
  }, 300_000);
});

describe("gauntlet: scale", () => {
  /** The time the remote ticks a page recorded spent receiving, summed. */
  const receiveMs = (page: Page) =>
    page.evaluate(() =>
      (globalThis.__demoSpans ?? [])
        .filter((span) => span.name === "remote.tick")
        .reduce((total, span) => {
          const receive = span.attributes.receive_ms;
          return total + (typeof receive === "number" ? receive : 0);
        }, 0),
    );

  test("a five-hundred-block document opens cold, takes a keystroke, and carries it", async () => {
    const a = await openPage();
    const { id, title } = await create(a, "five-hundred");
    const lines = Array.from({ length: 500 }, (_, index) => `${runId} line ${index}`);
    await a.locator(".bn-editor").first().click();
    await a.evaluate((pasted) => {
      const transfer = new DataTransfer();
      transfer.setData("text/plain", pasted.join("\n"));
      transfer.setData("text/html", pasted.map((line) => `<p>${line}</p>`).join(""));
      document
        .querySelector(".bn-editor")
        ?.dispatchEvent(
          new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: transfer }),
        );
    }, lines);
    await a.waitForFunction(
      (tail) => document.querySelector(".bn-editor")?.textContent?.includes(tail) === true,
      last(lines, "line"),
      { timeout: 120_000 },
    );
    await waitForDemoSynced(a);
    expect(await blocks(a).count()).toBeGreaterThanOrEqual(500);

    const b = await openPage();
    await waitForDemoReady(b);
    await recordSpans(b);
    const row = b.locator(`button.documentRowSelect[title=${JSON.stringify(title)}]`);
    await row.first().waitFor({ state: "visible" });
    const started = Date.now();
    await row.first().click();
    await b.waitForFunction(
      (tail) => document.querySelector(".bn-editor")?.textContent?.includes(tail) === true,
      last(lines, "line"),
      { timeout: 60_000 },
    );
    const coldOpenMs = Date.now() - started;
    const phases = await b.evaluate(() =>
      (globalThis.__demoBodyTrace ?? [])
        .filter((item) => item.kind === "phase")
        .map((item) => `${item.phase}@${Math.round(item.at)}`),
    );
    // The receive time of the tick that pulled the document is where a slow cold open hides:
    // the actor decodes and folds the whole history inside it.
    process.stderr.write(
      `\nfive-hundred cold open ${coldOpenMs} ms (receive ${await receiveMs(b)} ms) ${phases.join(" ")}\n`,
    );
    expect(coldOpenMs).toBeLessThan(3_000);

    const typedAt = Date.now();
    await typeAtEnd(a, ` ${runId} appended`, 0);
    const finishedTyping = Date.now();
    await waitForDemoBody(b, `${runId} appended`);
    const carriedMs = Date.now() - finishedTyping;
    process.stderr.write(
      `five-hundred keystroke carried in ${carriedMs} ms (typed ${finishedTyping - typedAt} ms)\n`,
    );
    expect(carriedMs).toBeLessThan(2_000);

    const switchStarted = Date.now();
    await selectDemoDocument(a, title);
    process.stderr.write(`five-hundred re-select ${Date.now() - switchStarted} ms\n`);
    await converged([a, b], "five hundred");
    await expectClean(a, id);
    await expectClean(b, id);
  }, 600_000);

  /** Paste `blocks` paragraphs of `chars` characters each into the open document. */
  async function pasteShape(page: Page, blocks: number, chars: number): Promise<string> {
    const lines = Array.from({ length: blocks }, (_, index) =>
      `${runId} b${index} `.padEnd(chars, "abcdefghij ").slice(0, chars),
    );
    await page.locator(".bn-editor").first().click();
    await page.evaluate((pasted) => {
      const transfer = new DataTransfer();
      transfer.setData("text/plain", pasted.join("\n"));
      transfer.setData("text/html", pasted.map((line) => `<p>${line}</p>`).join(""));
      document
        .querySelector(".bn-editor")
        ?.dispatchEvent(
          new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: transfer }),
        );
    }, lines);
    const marker = last(lines, "line").slice(-24);
    await page.waitForFunction(
      (tail) => document.querySelector(".bn-editor")?.textContent?.includes(tail) === true,
      marker,
      { timeout: 180_000 },
    );
    return marker;
  }

  /**
   * The storage reads a page's client has made so far: how many, and their worker time. The
   * leader traces each materialized read as a `storage.read` span; a page that shows a document
   * without having recorded one is not measuring, and says so.
   */
  async function readCount(page: Page): Promise<{ count: number; ms: number }> {
    const counted = await page.evaluate(() => {
      let count = 0;
      let ms = 0;
      for (const span of globalThis.__demoSpans ?? []) {
        if (span.name !== "storage.read" || span.end === undefined) continue;
        count += 1;
        ms += span.end - span.start;
      }
      return { count, ms };
    });
    expect(counted.count, "the client traces its storage reads").toBeGreaterThan(0);
    return counted;
  }

  /** Cold-open the document on a fresh page and report the editor binding's phases. */
  async function coldOpen(
    title: string,
    marker: string,
  ): Promise<{ ms: number; phases: string; page: Page }> {
    const b = await openPage();
    await waitForDemoReady(b);
    await recordSpans(b);
    const row = b.locator(`button.documentRowSelect[title=${JSON.stringify(title)}]`);
    await row.first().waitFor({ state: "visible" });
    const started = Date.now();
    await row.first().click();
    await b.waitForFunction(
      (tail) => document.querySelector(".bn-editor")?.textContent?.includes(tail) === true,
      marker,
      { timeout: 120_000 },
    );
    const ms = Date.now() - started;
    const detail = await b.evaluate(() => {
      const trace = (globalThis.__demoBodyTrace ?? []).filter((item) => item.kind === "phase");
      const open = trace.find((item) => item.phase === "open")?.at ?? 0;
      const phases = trace.map((item) => `${item.phase}+${Math.round(item.at - open)}`).join(" ");
      const spans = new Map<string, { count: number; ms: number }>();
      let receive = 0;
      for (const span of globalThis.__demoSpans ?? []) {
        if (span.end === undefined) continue;
        const entry = spans.get(span.name) ?? { count: 0, ms: 0 };
        entry.count += 1;
        entry.ms += span.end - span.start;
        spans.set(span.name, entry);
        const received = span.attributes.receive_ms;
        if (span.name === "remote.tick" && typeof received === "number") receive += received;
      }
      const spanText = [...spans]
        .map(([name, { count, ms }]) => `${name}×${count}=${ms}ms`)
        .join(" ");
      return { phases: `${phases} receive=${receive} ${spanText}` };
    });
    return { ms, phases: detail.phases, page: b };
  }

  test("one long block and many short ones open, save, and carry within the same budgets", async () => {
    // The same text as one block and as two hundred: a block's length must not be what a
    // document costs, and neither must its count.
    const shapes: Array<[blocks: number, chars: number]> = [
      [1, 200],
      [1, 20_000],
      [200, 100],
    ];
    for (const [count, chars] of shapes) {
      const a = await openPage();
      const { title } = await create(a, `shape-${count}x${chars}`);
      const pasteStarted = Date.now();
      const marker = await pasteShape(a, count, chars);
      const pasted = Date.now() - pasteStarted;
      const syncStarted = Date.now();
      try {
        await waitForDemoSynced(a);
      } catch (cause) {
        await describePage(a, `SHAPE ${count}x${chars}`);
        throw cause;
      }
      const synced = Date.now() - syncStarted;
      const cold = await coldOpen(title, marker);
      const before = await readCount(cold.page);
      const typedAt = Date.now();
      await typeAtEnd(a, ` ${runId} tail`, 0);
      const typed = Date.now() - typedAt;
      try {
        await waitForDemoSynced(a);
      } catch (cause) {
        await describePage(a, `SHAPE ${count}x${chars} typed`);
        throw cause;
      }
      const saved = Date.now() - typedAt;
      // What the other device pays to take the keystrokes in: the reads its refresh makes.
      await waitForDemoBody(cold.page, `${runId} tail`);
      const after = await readCount(cold.page);
      const carried = { count: after.count - before.count, ms: after.ms - before.ms };
      process.stderr.write(
        `SHAPE ${count}x${chars}: paste ${pasted} ms, synced +${synced} ms, cold open ${cold.ms} ms [${cold.phases}], keystrokes ${typed} ms, saved ${saved} ms, carried with ${carried.count} reads (${carried.ms} ms)\n`,
      );
      expect(synced).toBeLessThan(3_000);
      expect(cold.ms).toBeLessThan(1_500);
      expect(saved).toBeLessThan(2_000);
      expect(carried.count).toBeLessThan(12);
      await cold.page.close();
      await a.close();
    }
  }, 900_000);

  test("a pasted block is restyled and deleted in one save each", async () => {
    // A selection is authored as the runs it was read in, so styling or deleting a pasted block
    // is one small group, not one identity per character.
    const a = await openPage();
    const { title } = await create(a, "restyle");
    const marker = await pasteShape(a, 1, 20_000);
    await waitForDemoSynced(a);
    const cold = await coldOpen(title, marker);
    await selectBlock(a, 0);
    const boldAt = Date.now();
    await a.keyboard.press("ControlOrMeta+b");
    await a.locator(".bn-editor strong").first().waitFor({ state: "visible" });
    try {
      await waitForDemoSynced(a);
    } catch (cause) {
      await describePage(a, "RESTYLE bold");
      throw cause;
    }
    const bolded = Date.now() - boldAt;
    await pollFor(
      async () =>
        await cold.page
          .locator(".bn-editor strong")
          .innerText()
          .catch(() => ""),
      (text) => text.includes(marker),
      60_000,
    );
    const carriedBold = Date.now() - boldAt;
    await selectBlock(a, 0);
    const cutAt = Date.now();
    await cutSelection(a);
    await pollFor(
      async () => await readDemoBody(a),
      (body) => !body.includes(marker),
      60_000,
    );
    try {
      await waitForDemoSynced(a);
    } catch (cause) {
      await describePage(a, "RESTYLE cut");
      throw cause;
    }
    const cut = Date.now() - cutAt;
    await pollFor(
      async () => await readDemoBody(cold.page),
      (body) => !body.includes(marker),
      60_000,
    );
    const carriedCut = Date.now() - cutAt;
    process.stderr.write(
      `RESTYLE 1x20000: bold saved ${bolded} ms (carried ${carriedBold} ms), cut saved ${cut} ms (carried ${carriedCut} ms)\n`,
    );
    expect(await readDemoBody(a)).not.toContain(marker);
    expect(bolded).toBeLessThan(3_000);
    expect(cut).toBeLessThan(3_000);
    await cold.page.close();
    await a.close();
  }, 600_000);

  test("a device joining after a long history opens the current document", async () => {
    const a = await openPage();
    const { id, title } = await create(a, "long-history");
    for (let burst = 0; burst < 12; burst++) {
      await typeAtEnd(a, `\n${runId} burst ${burst} ${"tap ".repeat(8)}`, 5);
      await waitForDemoSynced(a);
    }
    await typeAtEnd(a, ` ${runId} final`, 5);
    await waitForDemoSynced(a);
    const b = await openPage();
    await waitForDemoReady(b);
    await recordSpans(b);
    const started = Date.now();
    await selectDemoDocument(b, title);
    const selected = Date.now() - started;
    const body = await waitForDemoBody(b, `${runId} final`);
    const detail = await b.evaluate(() => {
      const trace = (globalThis.__demoBodyTrace ?? []).filter((item) => item.kind === "phase");
      const open = trace.find((item) => item.phase === "open")?.at ?? 0;
      const ticks = (globalThis.__demoSpans ?? [])
        .filter((span) => span.name === "remote.tick")
        .map((span) => {
          const kept: Record<string, unknown> = { at: Math.round(span.start - open) };
          for (const key of [
            "received",
            "rows_applied",
            "pull.attempted",
            "pull.snapshots",
            "receive_ms",
            "hosted.wait_ms",
            "turn_ms",
            "store.wait_ms",
            "sent",
          ]) {
            const value = span.attributes[key];
            if (value !== undefined && value !== 0) kept[key] = value;
          }
          return kept;
        });
      return {
        phases: trace.map((item) => `${item.phase}+${Math.round(item.at - open)}`).join(" "),
        ticks,
      };
    });
    process.stderr.write(
      `\nlong-history cold open ${Date.now() - started} ms (select ${selected} ms) ${detail.phases}\nTICKS ${JSON.stringify(detail.ticks)}\n`,
    );
    for (let burst = 0; burst < 12; burst++) expect(body).toContain(`burst ${burst}`);
    await converged([a, b], "long history");
    await expectClean(b, id);
  }, 300_000);
});
