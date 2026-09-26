import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { Frame } from "../../src/browser/coordinator/protocol";

import { Origin, type Agent } from "../testkit/browser/tabs";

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
