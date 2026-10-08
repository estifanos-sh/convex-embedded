import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { Counter, Origin, type Tab, type Work } from "../testkit/browser/tabs";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

/**
 * An origin of `tabs` tabs, each watching one page of `rows` documents `watches` times, as an
 * application's components each subscribe to the list they render: the work from one keystroke
 * in the row at `at` until every tab's every watch shows it.
 */
async function keystroke(tabs: number, watches: number, rows: number, at: number): Promise<Work> {
  const origin = new Origin();
  origin.disk.answer = (bodies) => ({
    continueCursor: "end",
    isDone: true,
    page: bodies.map((body, index) => ({ _creationTime: index, _id: `documents|${index}`, body })),
  });
  const counter = new Counter(origin);
  const open: Tab[] = Array.from({ length: tabs }, (_, index) => origin.tab(`t${index}`));
  const probes = open.map((tab) => tab.open());
  expect(await origin.until(() => probes.every((probe) => probe.settled), 10_000)).toBe(true);
  for (const tab of open) for (let more = 1; more < watches; more += 1) tab.watch();
  const writer = open[0];
  for (let row = 0; row < rows; row += 1) {
    const write = writer?.write(`the text of document ${row}, as its editor holds it`);
    expect(await origin.until(() => write?.settled === true, 2_000)).toBe(true);
  }
  await origin.until(() => false, 100);
  const typed = `the text of document ${at}, as its editor holds it!`;
  const shown = (tab: Tab) => tab.seen.filter((rows) => rows[at] === typed).length >= watches;
  counter.counting = true;
  const edit = writer?.edit(at, typed);
  expect(await origin.until(() => edit?.settled === true && open.every(shown), 2_000)).toBe(true);
  await origin.until(() => false, 100);
  counter.counting = false;
  expect(origin.faults).toEqual([]);
  return counter.work;
}

/**
 * A keystroke edits one row of a page every tab watches. What crosses the workers' channels and
 * reaches each page is that row's change, not the page: the bytes stay level however many rows
 * the page holds, and a tab's own watches of the one query cross to it once between them.
 */
test("a keystroke's watch answers cross as the row it changed, whatever the page, as it scales", async () => {
  const scaling = new Scaling(
    [
      Scaling.linear("tabs", 2, 3),
      Scaling.constant("watches", 1, 3),
      Scaling.constant("rows", 2, 8),
    ],
    { slack: { posts: 4, bytes: 256, posted: 512, delivered: 4, handled: 4 } },
  );
  await hegel.testAsync(async (tc) => {
    const place = tc.draw(gs.integers({ minValue: 0, maxValue: 1_000 }));
    await scaling.check(tc, async (shape) => {
      const rows = shape["rows"] ?? 0;
      const work = await keystroke(shape["tabs"] ?? 0, shape["watches"] ?? 0, rows, place % rows);
      return {
        bytes: work.bytes,
        delivered: work.delivered,
        handled: work.handled,
        posted: work.posted,
        posts: work.posts,
      };
    });
  }, settings(4));
});
