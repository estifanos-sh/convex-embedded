import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { Counter, Origin, type Tab, type Work } from "../testkit/browser/tabs";
import { settings } from "../testkit/merge/history";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

/** What one failover spent: the channel work, and the messages between pages and workers. */
type Spent = Work & { messages: number };

/**
 * An origin of `tabs` open tabs, each watching `watches` queries, whose leader's page closes:
 * the work from the close until every other tab follows the next leader, each of whose watches
 * then sees a write made after the failover. The successor takes `promotion` ms to open the store.
 */
async function failover(tabs: number, watches: number, promotion = 0): Promise<Spent> {
  const origin = new Origin();
  const counter = new Counter(origin);
  const open: Tab[] = Array.from({ length: tabs }, (_, at) => origin.tab(`t${at}`));
  const probes = open.map((tab) => tab.open());
  expect(await origin.until(() => probes.every((probe) => probe.settled), 10_000)).toBe(true);
  for (const tab of open) for (let at = 1; at < watches; at += 1) tab.watch();
  const before = open[0]?.write("before");
  expect(await origin.until(() => before?.settled === true, 2_000)).toBe(true);
  await origin.until(() => open.every((tab) => tab.rows.includes("before")), 2_000);
  const owner = origin.owner();
  expect(owner).toBeDefined();
  const rest = open.filter((tab) => tab !== owner);
  origin.schedule = { death: () => 0, frame: () => 0, message: () => 0, open: () => promotion };
  origin.log = [];
  counter.counting = true;
  owner?.close();
  expect(
    await origin.until(
      () =>
        origin.leaders().length === 1 &&
        rest.every((tab) => {
          const state = tab.worker?.coordinator?.state.kind;
          return state === "leader" || state === "follower";
        }),
      20_000,
    ),
  ).toBe(true);
  // Every replayed watch is answered before the failover counts as done.
  await origin.until(() => false, 1_000);
  counter.counting = false;
  const messages = origin.log.filter((line) => line.includes(" => ")).length;
  origin.log = undefined;
  const after = rest[0]?.write("after");
  expect(await origin.until(() => after?.settled === true, 2_000)).toBe(true);
  expect(
    await origin.until(
      () =>
        rest.every((tab) => tab.seen.filter((rows) => rows.includes("after")).length === watches),
      2_000,
    ),
  ).toBe(true);
  expect(origin.faults).toEqual([]);
  return { ...counter.work, messages };
}

/**
 * A failover costs what the scope holds, linearly: at ten times the tabs, or ten times the watches
 * each tab holds, the channel frames sent, delivered to any endpoint and handled, and the page
 * messages grow at most as the followers and their watches do, however long the successor takes
 * to promote, and each follower's watches are replayed once, never a frame per pair of tabs.
 */
test("a leader failover spends linear work at 1x and 10x tabs and watches", async () => {
  await hegel.testAsync(async (tc) => {
    const tabs = tc.draw(gs.integers({ minValue: 3, maxValue: 4 }));
    const watches = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
    // A promotion slower than any retry the protocol keeps leaves every follower waiting on it.
    const promotion = tc.draw(gs.sampledFrom([0, 2_500]));
    // The closing tab's owner goes and the next one leads: frames cross between the rest and it,
    // and messages between every surviving page and its worker.
    const followers = (count: number, each: number) => (count - 2) * each;
    const pages = (count: number, each: number) => (count - 1) * each;
    const one = await failover(tabs, watches, promotion);
    expect(one.replayed).toBe((tabs - 2) * watches);
    const scaled = [
      { tabs: tabs * 10, watches, work: await failover(tabs * 10, watches, promotion) },
      { tabs, watches: watches * 10, work: await failover(tabs, watches * 10, promotion) },
    ];
    for (const { tabs: count, watches: each, work } of scaled) {
      expect(work.replayed).toBe((count - 2) * each);
      const frames = followers(count, each) / followers(tabs, watches);
      expect(work.sent).toBeLessThanOrEqual(one.sent * frames + 16);
      expect(work.delivered).toBeLessThanOrEqual(one.delivered * frames + 16);
      expect(work.handled).toBeLessThanOrEqual(one.handled * frames + 16);
      const messages = pages(count, each) / pages(tabs, watches);
      expect(work.messages).toBeLessThanOrEqual(one.messages * messages + 16);
    }
  }, settings(4));
});
