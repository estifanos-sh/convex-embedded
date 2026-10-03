import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { Frame } from "../../src/browser/coordinator/protocol";

import { EmbeddedAuthState, EmbeddedClient } from "../../src/runtime/client";
import { Drawn, Origin, Probe, type Agent, type Tab } from "../testkit/browser/tabs";
import { settings } from "../testkit/merge/history";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("browser tabs coordinate one store", () => {
  test("two writes issued at once from one tab each land under their own mutation id", async () => {
    const origin = new Origin();
    const a = origin.tab("a");
    const opened = a.open();
    expect(await origin.until(() => opened.settled, 2_000)).toBe(true);
    const writes = [a.write("w0"), a.write("w1")];
    expect(await origin.until(() => writes.every((write) => write.settled), 2_000)).toBe(true);
    expect(writes.map((write) => write.value)).toEqual(["w0", "w1"]);
    expect(origin.disk.rows).toEqual(["w0", "w1"]);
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

  test("a follower that asked for spans keeps receiving them once it leads", async () => {
    const origin = new Origin(true);
    const [a, b] = [origin.tab("a"), origin.tab("b")];
    const opened = [a.open(), b.open()];
    expect(await origin.until(() => opened.every((open) => open.settled), 2_000)).toBe(true);
    const spans: string[] = [];
    b.runner.trace.subscribe((span) => spans.push(span.name));
    expect(await origin.until(() => b.worker?.coordinator !== undefined, 1_000)).toBe(true);
    await vi.advanceTimersByTimeAsync(10);
    a.close();
    expect(await origin.until(() => b.worker?.coordinator?.state.kind === "leader", 2_000)).toBe(
      true,
    );
    spans.length = 0;
    const write = b.write("led");
    expect(await origin.until(() => write.settled, 2_000)).toBe(true);
    expect(await origin.until(() => spans.includes("remote.tick"), 2_000)).toBe(true);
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

  test("a follower promoting past a leader that died ignores that leader's last announcement", async () => {
    const origin = new Origin();
    const [a, b, c] = [origin.tab("a"), origin.tab("b"), origin.tab("c")];
    const opened = [a.open(), b.open(), c.open()];
    expect(await origin.until(() => opened.every((open) => open.settled), 2_000)).toBe(true);
    // The next leader's announcements to the last tab are still in flight when its worker dies.
    origin.schedule = {
      death: () => 0,
      frame: (from, to, frame) =>
        from.name.startsWith("b/") && to.name.startsWith("c/") && frame.op === "lead"
          ? undefined
          : 0,
      message: () => 0,
      open: () => 500,
    };
    a.dispatch("pagehide");
    expect(await origin.until(() => origin.channels.held.length > 0, 2_000)).toBe(true);
    b.worker?.die();
    expect(await origin.until(() => c.worker?.coordinator?.state.kind === "promoting", 2_000)).toBe(
      true,
    );
    origin.channels.release();
    const write = c.write("after");
    expect(await origin.until(() => write.settled, 4_000)).toBe(true);
    expect(c.errors.map(String)).toEqual([]);
    expect(write.state).toBe("resolved");
  });
});

/**
 * The browser lanes' multi-tab programs under drawn schedules: rounds of tab actions issued at
 * once, every hop between agents delayed by a drawn amount up to a drawn spread, FIFO per sender
 * and receiver, and a stopped worker's locks or a closed page's document lingering a drawn while. A
 * round must finish within a bound scaled to the spread, which no retry of the protocol's own
 * needs to reach, so a round that only a page timeout or a lucky retry ends is a stall.
 */
describe("browser tabs coordinate one store under every drawn program and schedule", () => {
  const SPREADS = [20, 250, 900];
  const bound = (spread: number) => Math.max(5_000, spread * 12);

  type Status = "opening" | "open" | "hidden" | "gone";
  type Kind = "open" | "write" | "read" | "hide" | "show" | "close" | "shut" | "kill";

  interface Issued {
    /** The tab was hidden or closed after issuing it, which may end it either way. */
    interrupted: boolean;
    kept: boolean;
    label: string;
    probe: Probe<unknown>;
    seen?: string[];
    tab: Tab;
  }

  class Program {
    readonly origin = new Origin();
    readonly status = new Map<Tab, Status>();
    readonly acknowledged = new Set<string>();
    readonly writes = new Map<string, Probe<unknown>>();
    readonly transcript: string[] = [];
    private named = 0;
    private exhausted: unknown;
    private ended = false;

    constructor(
      readonly tc: hegel.TestCase,
      readonly spread: number,
    ) {
      this.origin.schedule = new Drawn(
        (most) => this.delay(most),
        spread,
        () => Date.now(),
      );
    }

    /** A hop's delay; once the test case's data runs out, the case is discarded at its end. */
    delay(most: number): number {
      if (this.ended || this.exhausted !== undefined) return 0;
      try {
        return this.tc.draw(gs.integers({ minValue: 0, maxValue: most }));
      } catch (error) {
        this.exhausted = error;
        return 0;
      }
    }

    end(): void {
      this.ended = true;
      if (this.exhausted !== undefined) throw this.exhausted;
    }

    tabs(...statuses: Status[]): Tab[] {
      return [...this.status].filter(([, status]) => statuses.includes(status)).map(([tab]) => tab);
    }

    kinds(): Kind[] {
      const open = this.tabs("open");
      const owner = this.origin.owner();
      const kinds: Kind[] = [];
      if (this.tabs("opening", "open", "hidden").length < 3) kinds.push("open");
      if (open.length > 0) kinds.push("write", "read", "hide", "shut");
      if (this.tabs("hidden").length > 0) kinds.push("show");
      if (this.tabs("opening", "open", "hidden").length > 0) kinds.push("close");
      if (owner !== undefined && this.status.get(owner) === "open" && owner.worker?.answered) {
        kinds.push("kill");
      }
      return kinds;
    }

    /** One of `tabs`, the storage owner first, so a program shrinks toward acting on it. */
    choose(tabs: Tab[]): Tab {
      const owner = this.origin.owner();
      const ordered = [...tabs].sort((a, b) => Number(b === owner) - Number(a === owner));
      const tab = ordered[this.tc.draw(gs.integers({ minValue: 0, maxValue: ordered.length - 1 }))];
      if (tab === undefined) throw new Error("no tab to act on");
      return tab;
    }

    act(kind: Kind, issued: Issued[], after: Tab[]): void {
      if (kind === "open") {
        const tab = this.origin.tab(`t${this.named++}`);
        this.status.set(tab, "opening");
        this.transcript.push(`${tab.name} opens`);
        issued.push({
          interrupted: false,
          kept: false,
          label: `${tab.name} opens`,
          probe: tab.open(),
          tab,
        });
        return;
      }
      const tab = this.choose(
        kind === "show"
          ? this.tabs("hidden")
          : kind === "close"
            ? this.tabs("opening", "open", "hidden")
            : kind === "kill"
              ? this.tabs("open").filter((each) => each === this.origin.owner())
              : this.tabs("open"),
      );
      const label = `${tab.name} ${kind}s`;
      this.transcript.push(label);
      if (kind === "hide" || kind === "close" || kind === "shut" || kind === "kill") {
        for (const entry of issued) if (entry.tab === tab) entry.interrupted = true;
      }
      switch (kind) {
        case "write": {
          const body = `w${this.writes.size}`;
          const probe = tab.write(body);
          this.writes.set(body, probe);
          issued.push({
            interrupted: false,
            kept: false,
            label: `${tab.name} writes ${body}`,
            probe,
            tab,
          });
          return;
        }
        case "read":
          issued.push({
            interrupted: false,
            kept: false,
            label,
            probe: tab.read(),
            seen: [...this.acknowledged],
            tab,
          });
          return;
        case "hide":
          tab.dispatch("pagehide");
          this.status.set(tab, "hidden");
          return;
        case "show":
          tab.dispatch("pageshow");
          this.status.set(tab, "open");
          return;
        case "close":
          tab.close();
          this.status.set(tab, "gone");
          return;
        case "shut":
          issued.push({ interrupted: false, kept: true, label, probe: tab.shut(), tab });
          this.status.set(tab, "gone");
          after.push(tab);
          return;
        case "kill":
          tab.worker?.die();
          this.status.set(tab, "gone");
          after.push(tab);
      }
    }

    async round(round: number): Promise<void> {
      const issued: Issued[] = [];
      const after: Tab[] = [];
      const actions = this.tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
      this.transcript.push(`round ${round}:`);
      for (let action = 0; action < actions; action += 1) {
        this.act(this.tc.draw(gs.sampledFrom(this.kinds())), issued, after);
      }
      const required = issued.filter(({ interrupted, kept }) => kept || !interrupted);
      await this.step(`round ${round}`, () => required.every(({ probe }) => probe.settled));
      for (const { label, probe } of required) {
        if (probe.state === "rejected") this.fail(`"${label}" failed: ${String(probe.error)}`);
      }
      for (const tab of this.tabs("opening")) this.status.set(tab, "open");
      for (const tab of after) tab.close();
      this.acknowledge();
      for (const { label, probe, seen } of required) {
        const rows = Array.isArray(probe.value) ? probe.value.map(String) : [];
        const missing = (seen ?? []).filter((body) => !rows.includes(body));
        if (missing.length > 0) this.fail(`"${label}" missed acknowledged ${missing.join(", ")}`);
      }
      const open = this.tabs("open");
      await this.step(`round ${round} converges`, () =>
        open.every((tab) => [...this.acknowledged].every((body) => tab.rows.includes(body))),
      );
      this.acknowledge();
      for (const tab of open) {
        if (tab.errors.length > 0)
          this.fail(`${tab.name} saw ${tab.errors.map(String).join("; ")}`);
      }
      this.durable();
    }

    acknowledge(): void {
      for (const [body, probe] of this.writes) {
        if (probe.state === "resolved") this.acknowledged.add(body);
      }
    }

    durable(): void {
      const { rows } = this.origin.disk;
      if (new Set(rows).size !== rows.length)
        this.fail(`the disk applied a write twice: ${rows.join(", ")}`);
      const lost = [...this.acknowledged].filter((body) => !rows.includes(body));
      if (lost.length > 0) this.fail(`acknowledged ${lost.join(", ")} never reached the disk`);
      if (this.origin.faults.length > 0) this.fail(this.origin.faults.join("; "));
    }

    async step(label: string, done: () => boolean): Promise<void> {
      if (await this.origin.until(done, bound(this.spread))) return;
      this.fail(`"${label}" did not finish within ${bound(this.spread)} ms`);
    }

    fail(message: string): never {
      if (this.exhausted !== undefined) throw this.exhausted;
      throw new Error(
        `spread ${this.spread}: ${message}\n${this.transcript.join("\n")}\n${JSON.stringify(
          this.origin.tabs.map((tab) => ({
            errors: tab.errors.map(String),
            name: tab.name,
            rows: tab.rows,
            state: tab.worker?.coordinator?.state.kind,
            status: this.status.get(tab),
          })),
        )}`,
      );
    }
  }

  test("one leader writes at a time, every step of a tab that stays open finishes, and every acknowledged write is durable once and seen by every open tab", async () => {
    await hegel.testAsync(async (tc) => {
      vi.clearAllTimers();
      const program = new Program(tc, tc.draw(gs.sampledFrom(SPREADS)));
      try {
        const rounds = tc.draw(gs.integers({ minValue: 1, maxValue: 10 }));
        for (let round = 0; round < rounds; round += 1) await program.round(round);
      } finally {
        vi.clearAllTimers();
        program.end();
      }
    }, settings(2_000));
  }, 600_000);
});

/**
 * A hosted origin hands its store from leader to leader while the pages write: each write is
 * issued at a drawn moment around the handoff, and every hop and every step of the new leader's
 * hosted start (`start`, `identity`, `scope`) and pull takes a drawn while. Whatever a leader
 * committed, before, during or after its remote started, reaches the deployment exactly once.
 */
describe("a hosted store pushes every write across leader handoffs", () => {
  const SPREADS = [20, 250, 900];

  test("every acknowledged write is pushed exactly once, whenever it committed", async () => {
    await hegel.testAsync(async (tc) => {
      vi.clearAllTimers();
      const spread = tc.draw(gs.sampledFrom(SPREADS));
      const origin = new Origin(true);
      let ended = false;
      origin.schedule = new Drawn(
        (most) => (ended ? 0 : tc.draw(gs.integers({ minValue: 0, maxValue: most }))),
        spread,
        () => Date.now(),
      );
      const writes: Probe<unknown>[] = [];
      const transcript: string[] = [];
      try {
        let leader = origin.tab("t0");
        const first = leader.open();
        expect(await origin.until(() => first.settled, 20_000)).toBe(true);
        const handoffs = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
        for (let handoff = 0; handoff < handoffs; handoff += 1) {
          const next = origin.tab(`t${handoff + 1}`);
          const opened = next.open();
          expect(await origin.until(() => opened.settled, 20_000)).toBe(true);
          const before = tc.draw(gs.integers({ minValue: 0, maxValue: 2 }));
          for (let index = 0; index < before; index += 1) {
            const body = `w${writes.length}`;
            transcript.push(`${leader.name} writes ${body}`);
            writes.push(leader.write(body));
          }
          transcript.push(`${leader.name} closes`);
          leader.close();
          const after = tc.draw(gs.integers({ minValue: 1, maxValue: 2 }));
          for (let index = 0; index < after; index += 1) {
            await vi.advanceTimersByTimeAsync(
              tc.draw(gs.integers({ minValue: 0, maxValue: spread * 4 })),
            );
            const body = `w${writes.length}`;
            transcript.push(`${next.name} writes ${body}`);
            writes.push(next.write(body));
          }
          const settled = await origin.until(
            () => writes.every((write) => write.settled),
            Math.max(20_000, spread * 40),
          );
          if (!settled) throw new Error(`writes never settled:\n${transcript.join("\n")}`);
          leader = next;
        }
        const acknowledged = writes
          .filter((write) => write.state === "resolved")
          .map((write) => String(write.value));
        const pushed = await origin.until(
          () => acknowledged.every((body) => origin.disk.pushed.includes(body)),
          Math.max(20_000, spread * 40),
        );
        const message = `${transcript.join("\n")}\npushed ${origin.disk.pushed.join(", ")}`;
        if (!pushed) throw new Error(`a committed write was never pushed:\n${message}`);
        if (new Set(origin.disk.pushed).size !== origin.disk.pushed.length)
          throw new Error(`a write was pushed twice:\n${message}`);
        expect(origin.faults).toEqual([]);
      } finally {
        ended = true;
        vi.clearAllTimers();
      }
    }, settings(300));
  }, 600_000);
});

/**
 * A worker's hosted session authenticates as one identity. A page writes and then signs in,
 * switches user or signs out, at drawn moments, while its worker's session reconnects on every
 * pull and fetches its token again: a session never takes a token from after its identity
 * changed, so every write is pushed as the identity of the partition it was made in, never under
 * the next one.
 */
describe("a worker session pushes as the identity it was started for", () => {
  const CHANGES = ["ada", "bea", "clear"] as const;

  test("no write is pushed under another identity than its partition's", async () => {
    await hegel.testAsync(async (tc) => {
      vi.clearAllTimers();
      const origin = new Origin(true);
      let ended = false;
      const draw = (most: number) =>
        ended ? 0 : tc.draw(gs.integers({ minValue: 0, maxValue: most }));
      origin.schedule = new Drawn(draw, 40, () => Date.now());
      origin.disk.reconnects = () => true;
      const auth = new EmbeddedAuthState();
      const tab = origin.tab("a", auth);
      const client = new EmbeddedClient({
        authState: auth,
        hosted: { url: "https://hosted.example" },
        runner: tab.runner,
      });
      const transcript: string[] = [];
      try {
        const opened = new Probe(client.open());
        expect(await origin.until(() => opened.settled, 20_000)).toBe(true);
        tab.watch();
        tab.write("started");
        expect(
          await origin.until(
            () => origin.disk.sent.some((sent) => sent.body === "started"),
            20_000,
          ),
        ).toBe(true);
        const rounds = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
        let last: (typeof CHANGES)[number] = "clear";
        for (let round = 0; round < rounds; round += 1) {
          transcript.push(`w${round} in ${origin.disk.partition}`);
          tab.write(`w${round}`);
          await vi.advanceTimersByTimeAsync(draw(60));
          const change = tc.draw(gs.sampledFrom([...CHANGES]));
          last = change;
          transcript.push(`${change} in ${origin.disk.partition}`);
          if (change === "clear") client.auth.clear();
          else client.auth.set(async () => change);
          await vi.advanceTimersByTimeAsync(draw(60));
        }
        ended = true;
        await origin.until(() => false, 3_000);
        const misplaced = origin.disk.sent.filter((sent) => sent.as !== sent.partition);
        if (misplaced.length > 0)
          throw new Error(
            `pushed under another identity: ${JSON.stringify(misplaced)}\n${transcript.join("\n")}`,
          );
        // The session the last change started pushes what its partition holds.
        tab.write("ended");
        expect(await origin.until(() => origin.disk.held.length === 0, 20_000)).toBe(true);
        // The page learns the identity the deployment accepted for the last change.
        expect(auth.identity?.subject ?? null).toBe(last === "clear" ? null : last);
        expect(origin.faults).toEqual([]);
      } finally {
        ended = true;
        const closed = new Probe(client.close());
        await origin.until(() => closed.settled, 5_000);
        vi.clearAllTimers();
      }
    }, settings(60));
  }, 600_000);
});
