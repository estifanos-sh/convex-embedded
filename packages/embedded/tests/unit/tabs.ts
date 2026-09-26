import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { Origin } from "../testkit/browser/tabs";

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
});
