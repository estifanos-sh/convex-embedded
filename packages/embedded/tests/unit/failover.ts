import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { Counter, Drawn, Origin, type Tab, type Work } from "../testkit/browser/tabs";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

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
  for (const tab of open) for (let at = 1; at < watches; at += 1) tab.watch({ view: `${at}` });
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
 * A failover costs what the scope holds, linearly: the channel frames sent, delivered to any
 * endpoint and handled, and the page messages grow at most as the followers and their watches
 * do, however long the successor takes to promote, and each follower's watches are replayed
 * once, never a frame per pair of tabs.
 */
test("a leader failover spends work linear in its followers and watches as it scales", async () => {
  // The closing tab's owner goes and the next one leads, so the tabs are the followers and two.
  const scaling = new Scaling(
    [Scaling.linear("followers", 1, 2), Scaling.linear("watches", 1, 3)],
    {
      slack: { sent: 16, delivered: 16, handled: 16, messages: 16 },
    },
  );
  await hegel.testAsync(async (tc) => {
    // A promotion slower than any retry the protocol keeps leaves every follower waiting on it.
    const promotion = tc.draw(gs.sampledFrom([0, 2_500]));
    await scaling.check(tc, async (shape) => {
      const followers = shape["followers"] ?? 0;
      const watches = shape["watches"] ?? 0;
      const work = await failover(followers + 2, watches, promotion);
      expect(work.replayed).toBe(followers * watches);
      return {
        sent: work.sent,
        delivered: work.delivered,
        handled: work.handled,
        messages: work.messages,
      };
    });
  }, settings(4));
});

/**
 * Law: no worker beacons (AGENTS.md "Tabs": Failover). A follower sends one attach per term,
 * however slowly the frames between it and the leader travel, and still follows: the attach is
 * answered because the leader holds its term before announcing it, never because it was sent
 * again.
 */
test("a follower attaches once per term however slowly its frames travel", async () => {
  await hegel.testAsync(async (tc) => {
    const origin = new Origin();
    const attaches = new Map<string, number>();
    const open = origin.channels.open.bind(origin.channels);
    origin.channels.open = (agent, name) => {
      const endpoint = open(agent, name);
      const post = endpoint.postMessage.bind(endpoint);
      endpoint.postMessage = (frame) => {
        if (frame.op === "attach") {
          const key = `${frame.workerId}@${JSON.stringify(frame.term)}`;
          attaches.set(key, (attaches.get(key) ?? 0) + 1);
        }
        post(frame);
      };
      return endpoint;
    };
    // Every delay comes from a stream seeded by one draw: the hops happen in whatever order the
    // delays make, so drawing each as it happens would draw in a different order every run.
    let seed = tc.draw(gs.integers({ minValue: 1, maxValue: 2 ** 31 - 2 }));
    const next = (most: number) => {
      seed = (seed * 48_271) % 2_147_483_647;
      return seed % (most + 1);
    };
    let ended = false;
    origin.schedule = new Drawn(
      (most) => (ended ? 0 : next(most)),
      tc.draw(gs.sampledFrom([20, 900, 4_000])),
      () => Date.now(),
    );
    const tabs = Array.from(
      { length: tc.draw(gs.integers({ minValue: 2, maxValue: 4 })) },
      (_, at) => origin.tab(`t${at}`),
    );
    const probes = tabs.map((tab) => tab.open());
    const settled = await origin.until(() => probes.every((probe) => probe.settled), 120_000);
    ended = true;
    expect(settled).toBe(true);
    expect(
      tabs.every((tab) =>
        ["leader", "follower"].includes(tab.worker?.coordinator?.state.kind ?? ""),
      ),
    ).toBe(true);
    expect([...attaches.entries()].filter(([, sent]) => sent !== 1)).toEqual([]);
    expect(origin.faults).toEqual([]);
    vi.clearAllTimers();
  }, settings(20));
}, 600_000);

/**
 * An origin of three tabs whose two followers each have `pending` writes in flight to the leader
 * when its page closes: the work from the close until every write has settled under the next
 * leader or been reported indeterminate.
 */
async function handoff(pending: number): Promise<Spent> {
  const origin = new Origin();
  const counter = new Counter(origin);
  const open: Tab[] = Array.from({ length: 3 }, (_, at) => origin.tab(`t${at}`));
  const probes = open.map((tab) => tab.open());
  expect(await origin.until(() => probes.every((probe) => probe.settled), 10_000)).toBe(true);
  const owner = origin.owner();
  expect(owner).toBeDefined();
  const rest = open.filter((tab) => tab !== owner);
  // The writes' frames take longer to reach the leader than its page takes to close.
  origin.schedule = { death: () => 0, frame: () => 1_000, message: () => 0, open: () => 0 };
  const writes = rest.flatMap((tab) =>
    Array.from({ length: pending }, (_, at) => tab.write(`${tab.name}-${at}`)),
  );
  origin.log = [];
  counter.counting = true;
  owner?.close();
  origin.schedule = { death: () => 0, frame: () => 0, message: () => 0, open: () => 0 };
  expect(await origin.until(() => writes.every((write) => write.settled), 20_000)).toBe(true);
  await origin.until(() => false, 1_000);
  counter.counting = false;
  const messages = origin.log.filter((line) => line.includes(" => ")).length;
  origin.log = undefined;
  expect(origin.faults).toEqual([]);
  return { ...counter.work, messages };
}

/**
 * Law (Tabs: Handoff): the writes in flight when a leader goes are each settled once, under the
 * next leader or as indeterminate, at channel work linear in how many there are, never a frame
 * per pair of them.
 */
test("a leader failover hands off its pending writes in work linear in them as it scales", async () => {
  const scaling = new Scaling([Scaling.linear("pending", 1, 4)], {
    slack: { sent: 32, delivered: 32, handled: 32, messages: 32, replayed: 4 },
  });
  await hegel.testAsync(async (tc) => {
    await scaling.check(tc, async (shape) => {
      const work = await handoff(shape["pending"] ?? 0);
      return {
        sent: work.sent,
        delivered: work.delivered,
        handled: work.handled,
        messages: work.messages,
      };
    });
  }, settings(3));
});

/**
 * A browser compiles the artifact for the one worker that opens the store: a follower's page
 * compiles nothing, since no tab can hand a module to another, and a failover compiles once more
 * for its successor, whatever the tabs open.
 */
test("an origin compiles the artifact once per leader, whatever its tabs, as it scales", async () => {
  await new Scaling([Scaling.constant("tabs", 2, 4)]).run(3, async (shape) => {
    const origin = new Origin();
    const open = Array.from({ length: shape["tabs"] ?? 0 }, (_, at) => origin.tab(`t${at}`));
    const probes = open.map((tab) => tab.open());
    expect(await origin.until(() => probes.every((probe) => probe.settled), 10_000)).toBe(true);
    const opened = origin.compiles;
    expect(opened).toBe(1);
    const owner = origin.owner();
    owner?.close();
    const rest = open.filter((tab) => tab !== owner);
    expect(
      await origin.until(
        () =>
          origin.leaders().length === 1 &&
          rest.every((tab) =>
            ["leader", "follower"].includes(tab.worker?.coordinator?.state.kind ?? ""),
          ),
        20_000,
      ),
    ).toBe(true);
    await origin.until(() => false, 500);
    expect(origin.faults).toEqual([]);
    // The successor's page compiles and hands the module over; its worker compiles none.
    expect(origin.compiles - opened).toBe(1);
    return { opened, failover: origin.compiles - opened };
  });
});
