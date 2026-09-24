import { describe, expect, test } from "vitest";

import { Core } from "../../src/runtime/core";
import type { RuntimeStorageWriter } from "../../src/storage/types";
import { forged } from "../testkit/value";

const core = () =>
  new Core(
    {},
    forged<RuntimeStorageWriter>({ clock: { read: () => Date.now() } }),
    { hash: "0".repeat(64), tables: [] },
    {},
  );

const pause = () => new Promise((resolve) => setTimeout(resolve, 5));

describe("entropy spans", () => {
  test("two clients in one process each keep their own frozen clock, and the real one returns", async () => {
    const [left, right] = [core(), core()];
    const observe = async () => {
      const first = Date.now();
      await pause();
      return [first, Date.now()];
    };
    const [seen, other] = await Promise.all([
      left.entropy(1_000, "left", observe),
      right.entropy(2_000, "right", observe),
    ]);
    expect(seen).toEqual([1_000, 1_000]);
    expect(other).toEqual([2_000, 2_000]);
    expect(Math.abs(Date.now() - new Date().getTime())).toBeLessThan(1_000);
    expect(Date.now()).toBeGreaterThan(1_600_000_000_000);
  });

  test("a read settles behind another client's span", async () => {
    const [left, right] = [core(), core()];
    let released = false;
    const span = left.entropy(1_000, "left", async () => {
      await pause();
      released = true;
    });
    await Promise.resolve();
    await right.settle();
    expect(released).toBe(true);
    await span;
  });
});
