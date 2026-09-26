import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { Frame } from "../../src/browser/coordinator/protocol";

import { Drawn, Origin, type Agent, type Probe, type Tab } from "../testkit/browser/tabs";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("browser tabs coordinate one store", () => {
  test("two tabs elect one owner and each sees the other's writes", async () => {
    const origin = new Origin();
    const a = origin.tab("a");
    const b = origin.tab("b");
    const opened = [a.open(), b.open()];
    expect(await origin.until(() => opened.every((open) => open.settled), 2_000)).toBe(true);
    expect(opened.map((open) => open.state)).toEqual(["resolved", "resolved"]);
    expect(origin.owner()).toBe(a);
    const writes = [b.write("from-b"), a.write("from-a")];
    expect(
      await origin.until(
        () => [a, b].every((tab) => tab.rows.length === 2) && writes.every((w) => w.settled),
        2_000,
      ),
    ).toBe(true);
    expect(writes.map((write) => write.state)).toEqual(["resolved", "resolved"]);
  });

  test("a follower whose owner leaves before it attaches takes the store over", async () => {
    const origin = new Origin();
    const a = origin.tab("a");
    const b = origin.tab("b");
    const first = a.open();
    expect(await origin.until(() => first.settled, 2_000)).toBe(true);
    // The new tab's worker hears no leader before the owner's page goes; its page's queued lock
    // then arrives while its init is still unanswered.
    origin.schedule = { death: () => 0, frame: () => undefined, message: () => 0 };
    const opened = b.open();
    expect(await origin.until(() => b.worker?.coordinator !== undefined, 1_000)).toBe(true);
    a.close();
    origin.channels.release();
    expect(await origin.until(() => opened.settled, 5_000)).toBe(true);
    expect(opened.state).toBe("resolved");
    expect(origin.owner()).toBe(b);
    const read = b.read();
    expect(await origin.until(() => read.settled, 1_000)).toBe(true);
    expect(read.state).toBe("resolved");
  });

  test("a follower attaches to a leader whose answers take longer than a retry", async () => {
    const origin = new Origin();
    const a = origin.tab("a");
    const b = origin.tab("b");
    const first = a.open();
    expect(await origin.until(() => first.settled, 2_000)).toBe(true);
    // The leader answers each attach after 1.5 s, and every seek after the first after 3 s: each
    // answer lands after the follower's retry and before the next announcement reaches it.
    let leads = 0;
    const frame = (from: Agent, _to: Agent, sent: Frame) => {
      if (!from.name.startsWith("a/")) return 0;
      if (sent.op === "attached") return 1_500;
      if (sent.op === "lead") return (leads += 1) === 1 ? 0 : 3_000;
      return 0;
    };
    origin.schedule = { death: () => 0, frame, message: () => 0 };
    const opened = b.open();
    // The first answer is on its way at once; nothing but discarding it keeps the follower out.
    expect(await origin.until(() => opened.settled, 2_000)).toBe(true);
    expect(opened.state).toBe("resolved");
    const write = b.write("slow");
    expect(await origin.until(() => write.settled, 4_000)).toBe(true);
    expect(write.state).toBe("resolved");
  });

  test("a follower promoting to owner ignores its outgoing leader's last announcement", async () => {
    const origin = new Origin();
    const [a, b, c] = [origin.tab("a"), origin.tab("b"), origin.tab("c")];
    const opened = [a.open(), b.open()];
    expect(await origin.until(() => opened.every((open) => open.settled), 2_000)).toBe(true);
    // The leader answers a new tab's seek, and the answer is still in flight when its page goes.
    origin.schedule = {
      death: () => 0,
      frame: (from, _to, frame) =>
        from.name.startsWith("a/") && frame.op === "lead" ? undefined : 0,
      message: () => 0,
      open: () => 500,
    };
    const late = c.open();
    expect(await origin.until(() => origin.channels.held.length > 0, 1_000)).toBe(true);
    a.close();
    expect(await origin.until(() => b.worker?.coordinator?.state.kind === "promoting", 1_000)).toBe(
      true,
    );
    origin.channels.release();
    expect(await origin.until(() => late.settled, 4_000)).toBe(true);
    expect(late.state).toBe("resolved");
    expect(b.errors.map(String)).toEqual([]);
    expect(origin.owner()).toBe(b);
    expect(b.worker?.coordinator?.state.kind).toBe("leader");
  });
});

/**
 * The browser lanes' multi-tab scenarios under drawn schedules: every hop between agents is
 * delayed by up to a spread, FIFO per sender and receiver, and a terminated worker or a closed
 * page's document lingers for a drawn while. Each step must finish within a bound scaled to the
 * spread, which no retry of the protocol's own needs to reach, so a step that only a page timeout
 * or a lucky retry ends is a stall.
 */
describe("browser tabs stay live under every drawn schedule", () => {
  const SEEDS = 120;
  const SPREADS = [20, 250, 900];
  // A step crosses a few hops, a store open and a worker's death, each up to a few spreads.
  const step = (spread: number) => Math.max(5_000, spread * 12);

  class Run {
    readonly origin = new Origin();

    constructor(
      readonly seed: number,
      readonly spread: number,
    ) {
      this.origin.schedule = new Drawn(seed, spread, () => Date.now());
    }

    tab(name: string): Tab {
      return this.origin.tab(name);
    }

    async step(label: string, done: () => boolean): Promise<void> {
      if (await this.origin.until(done, step(this.spread))) return;
      throw new Error(
        `seed ${this.seed}, spread ${this.spread}: "${label}" did not finish within ${step(this.spread)} ms: ${JSON.stringify(
          this.origin.tabs.map((tab) => ({
            errors: tab.errors.map(String),
            name: tab.name,
            rows: tab.rows,
            state: tab.worker?.coordinator?.state.kind,
          })),
        )}`,
      );
    }

    async all(label: string, probes: Probe<unknown>[]): Promise<void> {
      await this.step(label, () => probes.every((probe) => probe.settled));
      const failed = probes.filter((probe) => probe.state === "rejected");
      if (failed.length > 0) {
        throw new Error(
          `seed ${this.seed}: "${label}" failed: ${failed.map((p) => String(p.error)).join("; ")}`,
        );
      }
    }

    async converge(label: string, tabs: Tab[], rows: string[]): Promise<void> {
      await this.step(label, () =>
        tabs.every((tab) => rows.every((row) => tab.rows.includes(row))),
      );
      for (const tab of tabs) expect(tab.errors.map(String), `seed ${this.seed}`).toEqual([]);
    }
  }

  const scenarios: Record<string, (run: Run) => Promise<void>> = {
    simultaneous: async (run) => {
      const [a, b] = [run.tab("a"), run.tab("b")];
      await run.all("both open", [a.open(), b.open()]);
      await run.all("both write", [b.write("from-b"), a.write("from-a")]);
      await run.converge("both see both", [a, b], ["from-a", "from-b"]);
    },
    handoff: async (run) => {
      const [a, b] = [run.tab("a"), run.tab("b")];
      await run.all("a opens", [a.open()]);
      await run.all("b opens", [b.open()]);
      await run.all("a writes", [a.write("owner")]);
      await run.converge("b sees a", [b], ["owner"]);
      a.dispatch("pagehide");
      await run.all("b reads after a hid", [b.read()]);
      await run.all("b writes after a hid", [b.write("follower")]);
      const c = run.tab("c");
      await run.all("c opens", [c.open()]);
      await run.converge("c converges", [c], ["owner", "follower"]);
      b.close();
      await run.all("c reads after b closed", [c.read()]);
      await run.all("c writes after b closed", [c.write("second")]);
      await run.converge("c sees its write", [c], ["owner", "follower", "second"]);
    },
    late: async (run) => {
      const [a, b] = [run.tab("a"), run.tab("b")];
      await run.all("a opens", [a.open()]);
      await run.all("b opens", [b.open()]);
      await run.all("a writes", [a.write("seed")]);
      await run.converge("a and b see it", [a, b], ["seed"]);
      const c = run.tab("c");
      await run.all("c opens", [c.open()]);
      await run.converge("c sees the existing result", [c], ["seed"]);
      c.close();
      const reloadedC = run.tab("c2");
      await run.all("c reopens", [reloadedC.open()]);
      await run.converge("reloaded c sees it", [reloadedC], ["seed"]);
      a.close();
      const reloadedA = run.tab("a2");
      await run.all("a reopens", [reloadedA.open()]);
      await run.converge("every page sees it", [reloadedA, b, reloadedC], ["seed"]);
    },
    cached: async (run) => {
      const [a, b] = [run.tab("a"), run.tab("b")];
      await run.all("a opens", [a.open()]);
      await run.all("b opens", [b.open()]);
      await run.all("a writes", [a.write("before")]);
      a.dispatch("pagehide");
      await run.all("b writes while a is cached", [b.write("during")]);
      a.dispatch("pageshow");
      await run.converge("a returns and sees b's write", [a, b], ["before", "during"]);
      await run.all("a writes as a follower", [a.write("after")]);
      await run.converge("both see it", [a, b], ["before", "during", "after"]);
    },
    graceful: async (run) => {
      const [a, b, c] = [run.tab("a"), run.tab("b"), run.tab("c")];
      await run.all("three open at once", [a.open(), b.open(), c.open()]);
      await run.all("each writes", [a.write("a0"), b.write("b0"), c.write("c0")]);
      const leader = run.origin.owner();
      if (leader === undefined) throw new Error(`seed ${run.seed}: no owner`);
      const rest = [a, b, c].filter((tab) => tab !== leader);
      const pending = rest.map((tab) => tab.write(`${tab.name}1`));
      await run.all("the leader closes its client", [leader.shut()]);
      leader.close();
      await run.all("the followers' writes land", pending);
      await run.converge("the followers see every write", rest, [
        "a0",
        "b0",
        "c0",
        ...rest.map((tab) => `${tab.name}1`),
      ]);
    },
    handover: async (run) => {
      const [a, b, c] = [run.tab("a"), run.tab("b"), run.tab("c")];
      await run.all("three open", [a.open(), b.open(), c.open()]);
      await run.all("one writes", [a.write("before")]);
      await run.converge("each sees it", [a, b, c], ["before"]);
      const leader = run.origin.owner();
      if (leader === undefined) throw new Error(`seed ${run.seed}: no owner`);
      const [survivor, closing] = [a, b, c].filter((tab) => tab !== leader);
      if (survivor === undefined || closing === undefined) throw new Error("no followers");
      const shut = closing.shut();
      leader.close();
      await run.all("a follower closes its client while the leader goes", [shut]);
      closing.close();
      await run.all("the survivor writes", [survivor.write("after")]);
      await run.converge("the survivor sees both", [survivor], ["before", "after"]);
      await run.step("the survivor owns the store", () => run.origin.owner() === survivor);
    },
    reload: async (run) => {
      let page = run.tab("a");
      await run.all("a opens", [page.open()]);
      await run.all("a writes", [page.write("seeded")]);
      for (let round = 0; round < 3; round += 1) {
        page.close();
        const interrupted = run.tab(`opening-${round}`);
        void interrupted.open();
        interrupted.close();
        page = run.tab(`reloaded-${round}`);
        await run.all(`reload ${round} opens`, [page.open()]);
        await run.converge(`reload ${round} sees the row`, [page], ["seeded"]);
      }
      await run.step("the last reload owns the store", () => run.origin.owner() === page);
    },
    killed: async (run) => {
      const [a, b] = [run.tab("a"), run.tab("b")];
      await run.all("a opens", [a.open()]);
      await run.all("b opens", [b.open()]);
      await run.all("b writes", [b.write("before-kill")]);
      await run.converge("both see it", [a, b], ["before-kill"]);
      const leader = run.origin.owner();
      const follower = leader === a ? b : a;
      leader?.worker?.die();
      await run.all("the follower writes after the leader's worker died", [
        follower.write("after-kill"),
      ]);
      await run.converge("the follower sees it", [follower], ["before-kill", "after-kill"]);
    },
    churn: async (run) => {
      const [a, b, c] = [run.tab("a"), run.tab("b"), run.tab("c")];
      await run.all("three open", [a.open(), b.open(), c.open()]);
      await run.all("each writes", [a.write("a0"), b.write("b0"), c.write("c0")]);
      const rows = ["a0", "b0", "c0"];
      await run.converge("each sees all", [a, b, c], rows);
      void a.write("closing");
      a.close();
      let active = [b, c];
      for (let index = 0; index < 12; index += 1) {
        const tab = active[index % 2];
        if (tab === undefined) throw new Error("no tab");
        await run.all(`stress write ${index}`, [tab.write(`s${index}`)]);
        rows.push(`s${index}`);
        if (index === 5) {
          c.close();
          const reloaded = run.tab("c2");
          await run.all("c reloads", [reloaded.open()]);
          active = [b, reloaded];
        }
        await run.converge(`stress bodies ${index}`, active, rows);
      }
      const d = run.tab("d");
      await run.all("fresh page opens", [d.open()]);
      await run.converge("fresh page catches up", [d], rows);
    },
  };

  for (const [name, scenario] of Object.entries(scenarios)) {
    for (const spread of SPREADS) {
      test(`${name}: every step finishes under ${SEEDS} schedules spread over ${spread} ms`, async () => {
        for (let seed = 1; seed <= SEEDS; seed += 1) await scenario(new Run(seed, spread));
      }, 120_000);
    }
  }
});
