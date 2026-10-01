import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { Origin, type Tab } from "../testkit/browser/tabs";
import { settings } from "../testkit/merge/history";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

/** What one failover spent: channel frames posted, delivered and handled, and page messages. */
interface Work {
  /** Frames a worker posted to a channel. */
  sent: number;
  /** Frames a listening worker handled. */
  handled: number;
  /** Messages between a page and its worker, either way. */
  messages: number;
  /** Watches the followers replayed to the new leader, as handled `watch.open` requests. */
  replayed: number;
}

type Opened = ReturnType<Origin["channels"]["open"]>;

/** Counts what crosses every channel endpoint the workers open, from `counting` on. */
class Counter {
  counting = false;
  readonly work: Work = { sent: 0, handled: 0, messages: 0, replayed: 0 };

  constructor(origin: Origin) {
    const open = origin.channels.open.bind(origin.channels);
    origin.channels.open = (agent, name) => this.endpoint(open(agent, name));
  }

  private endpoint(endpoint: Opened): Opened {
    let listening = 0;
    const add = endpoint.addEventListener.bind(endpoint);
    const remove = endpoint.removeEventListener.bind(endpoint);
    const post = endpoint.postMessage.bind(endpoint);
    const receive = endpoint.receive.bind(endpoint);
    endpoint.addEventListener = (type, callback) => {
      listening += 1;
      add(type, callback);
    };
    endpoint.removeEventListener = (type, callback) => {
      listening -= 1;
      remove(type, callback);
    };
    endpoint.postMessage = (frame) => {
      if (this.counting) this.work.sent += 1;
      post(frame);
    };
    endpoint.receive = (frame) => {
      if (this.counting && listening > 0 && endpoint.agent.alive && !endpoint.agent.stopped) {
        this.work.handled += 1;
        if (frame.op === "request" && frame.request.op === "watch.open") this.work.replayed += 1;
      }
      receive(frame);
    };
    return endpoint;
  }
}

/**
 * An origin of `tabs` open tabs, each watching `watches` queries, whose leader's page closes:
 * the work from the close until every other tab follows the next leader, each of whose watches
 * then sees a write made after the failover.
 */
async function failover(tabs: number, watches: number): Promise<Work> {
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
 * each tab holds, the channel frames sent and handled and the page messages grow at most as the
 * followers and their watches do, and each follower's watches are replayed once, never a frame
 * per pair of tabs.
 */
test("a leader failover spends linear work at 1x and 10x tabs and watches", async () => {
  await hegel.testAsync(async (tc) => {
    const tabs = tc.draw(gs.integers({ minValue: 3, maxValue: 4 }));
    const watches = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
    // The closing tab's owner goes and the next one leads: frames cross between the rest and it,
    // and messages between every surviving page and its worker.
    const followers = (count: number, each: number) => (count - 2) * each;
    const pages = (count: number, each: number) => (count - 1) * each;
    const one = await failover(tabs, watches);
    expect(one.replayed).toBe((tabs - 2) * watches);
    const scaled = [
      { tabs: tabs * 10, watches, work: await failover(tabs * 10, watches) },
      { tabs, watches: watches * 10, work: await failover(tabs, watches * 10) },
    ];
    for (const { tabs: count, watches: each, work } of scaled) {
      expect(work.replayed).toBe((count - 2) * each);
      const frames = followers(count, each) / followers(tabs, watches);
      expect(work.sent).toBeLessThanOrEqual(one.sent * frames + 16);
      expect(work.handled).toBeLessThanOrEqual(one.handled * frames + 16);
      const messages = pages(count, each) / pages(tabs, watches);
      expect(work.messages).toBeLessThanOrEqual(one.messages * messages + 16);
    }
  }, settings(4));
});
