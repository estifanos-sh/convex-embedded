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
});
