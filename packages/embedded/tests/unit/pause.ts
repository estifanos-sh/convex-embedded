import { describe, expect, test } from "vite-plus/test";

import { hold, pause } from "../../src/lib/pause";

describe("pause registry", () => {
  test("costs nothing and defers nothing when no test is holding", () => {
    // `undefined` rather than a resolved promise: awaiting a no-op still costs a microtask, which
    // would reorder the very interleavings a hold exists to pin.
    expect(pause("unheld")).toBeUndefined();
  });

  test("freezes production code at the label until the test releases it", async () => {
    const guard = hold("write");
    const order: string[] = [];
    try {
      const held = (async () => {
        order.push("reached");
        const gate = pause("write");
        if (gate) await gate;
        order.push("resumed");
      })();

      const paused = await guard.waitForBlocked();
      expect(paused).toBeDefined();
      // The agitation window: production is frozen here, so this ordering is chosen, not raced.
      order.push("agitated");
      paused?.unpause();
      await held;

      expect(order).toEqual(["reached", "agitated", "resumed"]);
    } finally {
      guard.release();
    }
  });

  test("makes the held call fail when the point is asked to survive one", async () => {
    const guard = hold("write");
    try {
      const held = (async () => {
        const gate = pause("write");
        if (gate) await gate;
      })();
      const paused = await guard.waitForBlocked();
      paused?.injectError(new Error("store refused"));
      paused?.unpause();
      await expect(held).rejects.toThrow("store refused");
    } finally {
      guard.release();
    }
  });

  test("pairs each arrival with its own guard", async () => {
    const guard = hold("write");
    const done: number[] = [];
    try {
      const first = (async () => {
        const gate = pause("write");
        if (gate) await gate;
        done.push(1);
      })();
      const second = (async () => {
        const gate = pause("write");
        if (gate) await gate;
        done.push(2);
      })();

      // Releasing the second arrival first proves the queue pairs arrivals to guards rather than
      // releasing whichever happens to be at the head.
      const a = await guard.waitForBlocked();
      const b = await guard.waitForBlocked();
      b?.unpause();
      await second;
      expect(done).toEqual([2]);
      a?.unpause();
      await first;
      expect(done).toEqual([2, 1]);
    } finally {
      guard.release();
    }
  });

  test("frees anything still blocked when the hold is released", async () => {
    const guard = hold("write");
    const held = (async () => {
      const gate = pause("write");
      if (gate) await gate;
      return "resumed";
    })();
    await guard.waitForBlocked();
    guard.release();
    await expect(held).resolves.toBe("resumed");
    // Released labels stop blocking, so a later arrival must not hang.
    expect(pause("write")).toBeUndefined();
  });

  test("reports that production never arrived instead of hanging", async () => {
    const guard = hold("never");
    const blocked = guard.waitForBlocked();
    guard.release();
    await expect(blocked).resolves.toBeUndefined();
  });

  test("refuses a colliding hold rather than crossing two tests", () => {
    const guard = hold("write");
    try {
      expect(() => hold("write")).toThrow("Already holding write");
    } finally {
      guard.release();
    }
  });
});
