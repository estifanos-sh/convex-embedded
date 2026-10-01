import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { Counter, Drawn, Origin, type Probe, type Tab } from "../testkit/browser/tabs";
import { settings } from "../testkit/merge/history";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

/** An origin of `count` open tabs, each watching the documents once, and its counter. */
async function opened(count: number): Promise<{ counter: Counter; origin: Origin; tabs: Tab[] }> {
  const origin = new Origin();
  const counter = new Counter(origin);
  const tabs = Array.from({ length: count }, (_, at) => origin.tab(`t${at}`));
  const probes = tabs.map((tab) => tab.open());
  expect(await origin.until(() => probes.every((probe) => probe.settled), 10_000)).toBe(true);
  expect(probes.map((probe) => probe.state)).toEqual(tabs.map(() => "resolved"));
  return { counter, origin, tabs };
}

/**
 * A follower's request crosses to its leader and its answer back, each frame reaching the one
 * worker it is for: at ten times the tabs a read is delivered as often as at one, and no other
 * worker of the scope handles, or is even handed, any of it.
 */
test("a follower's read reaches only its leader at 1x and 10x tabs", async () => {
  await hegel.testAsync(async (tc) => {
    const tabs = tc.draw(gs.integers({ minValue: 3, maxValue: 4 }));
    const read = async (count: number) => {
      const { counter, origin, tabs: open } = await opened(count);
      const follower = open.find((tab) => tab !== origin.owner());
      counter.counting = true;
      const probe = follower?.read();
      expect(await origin.until(() => probe?.settled === true, 2_000)).toBe(true);
      await origin.until(() => false, 100);
      counter.counting = false;
      expect(probe?.state).toBe("resolved");
      return counter.work;
    };
    const one = await read(tabs);
    const scaled = await read(tabs * 10);
    expect(one.delivered).toBe(one.sent);
    expect(scaled.delivered).toBe(scaled.sent);
    expect(scaled.delivered).toBe(one.delivered);
  }, settings(4));
});

/**
 * A watch answer reaches its subscribers and no one else: one frame per follower watch of the
 * query, whatever the tabs that hold no watch of it.
 */
test("a watch answer is delivered once to each follower subscriber", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 2, maxValue: 12 }));
    const { counter, origin, tabs } = await opened(count);
    const owner = origin.owner();
    let subscribers = 0;
    for (const tab of tabs) {
      if (tab === owner) continue;
      const extra = tc.draw(gs.integers({ minValue: 0, maxValue: 2 }));
      for (let at = 0; at < extra; at += 1) tab.watch();
      subscribers += 1 + extra;
    }
    await origin.until(() => false, 100);
    counter.counting = true;
    const write = owner?.write("answer");
    expect(await origin.until(() => write?.settled === true, 2_000)).toBe(true);
    expect(await origin.until(() => tabs.every((tab) => tab.rows.includes("answer")), 2_000)).toBe(
      true,
    );
    await origin.until(() => false, 100);
    counter.counting = false;
    expect(counter.work.delivered).toBe(subscribers);
    expect(counter.work.handled).toBe(subscribers);
  }, settings(4));
});

/**
 * Requests in flight when the leader's worker dies, under drawn hop delays: every request a
 * follower's page made settles, an acknowledged write lands on the disk exactly once, the disk
 * applies no write twice, and no leader handles one request of one term twice.
 */
test("a handoff loses and duplicates no request under drawn schedules", async () => {
  await hegel.testAsync(async (tc) => {
    vi.clearAllTimers();
    const { origin, tabs } = await opened(tc.draw(gs.integers({ minValue: 3, maxValue: 4 })));
    const handled = new Map<string, number>();
    const open = origin.channels.open.bind(origin.channels);
    origin.channels.open = (agent, name) => {
      const endpoint = open(agent, name);
      const receive = endpoint.receive.bind(endpoint);
      endpoint.receive = (frame) => {
        if (frame.op === "request" && endpoint.open && endpoint.listening) {
          const key = `${frame.term.fence}:${frame.workerId}:${frame.request.id}`;
          handled.set(key, (handled.get(key) ?? 0) + 1);
        }
        receive(frame);
      };
      return endpoint;
    };
    const owner = origin.owner();
    const rest = tabs.filter((tab) => tab !== owner);
    let ended = false;
    origin.schedule = new Drawn(
      (most) => (ended ? 0 : tc.draw(gs.integers({ minValue: 0, maxValue: most }))),
      tc.draw(gs.sampledFrom([20, 250, 900])),
      () => Date.now(),
    );
    const writes = new Map<string, Probe<unknown>>();
    const reads: Probe<unknown>[] = [];
    for (const tab of rest) {
      const actions = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      for (let at = 0; at < actions; at += 1) {
        if (tc.draw(gs.booleans())) {
          const body = `${tab.name}-${at}`;
          writes.set(body, tab.write(body));
        } else reads.push(tab.read());
      }
    }
    await origin.until(() => false, tc.draw(gs.integers({ minValue: 0, maxValue: 300 })));
    owner?.worker?.die();
    const probes = [...writes.values(), ...reads];
    const settled = await origin.until(() => probes.every((probe) => probe.settled), 20_000);
    ended = true;
    expect(settled).toBe(true);
    const { rows } = origin.disk;
    expect(new Set(rows).size).toBe(rows.length);
    for (const [body, probe] of writes) {
      if (probe.state === "resolved") expect(rows).toContain(body);
    }
    expect([...handled.values()].every((times) => times === 1)).toBe(true);
    expect(origin.faults).toEqual([]);
    vi.clearAllTimers();
  }, settings(40));
}, 600_000);
