import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { internal } from "../../src/component/_generated/api";
import { Host } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 600_000 });

const TICKS = 6;

/**
 * Each cron interval, a drawn number of request rows around `rate` lapse, and the cron's sweep
 * runs with whatever it schedules; returns the lapsed rows left after each interval and the most
 * one sweep execution read.
 */
async function steady(tc: hegel.TestCase, rate: number) {
  const host = new Host();
  const left: number[] = [];
  let widest = 0;
  let serial = 0;
  for (let tick = 0; tick < TICKS; tick += 1) {
    const lapsed = tc.draw(gs.integers({ minValue: rate / 2, maxValue: rate * 2 }));
    const live = tc.draw(gs.integers({ minValue: 0, maxValue: 8 }));
    await host.convex.run(async (ctx) => {
      for (let row = 0; row < lapsed + live; row += 1) {
        serial += 1;
        await ctx.db.insert("replays", {
          tokenHash: `token:${serial}`,
          fingerprint: "f",
          replicaId: "0123456789abcdef0123456789abcdef",
          mutationId: `m:${serial}`,
          expiresAt: row < lapsed ? serial : Date.now() + 3_600_000,
        });
      }
    });
    const swept = await host.measure((ctx) => ctx.runMutation(internal.protocol.replaySweep, {}));
    widest = Math.max(widest, swept.cost.documentsRead);
    await host.folds();
    left.push(
      await host.convex.run(
        async (ctx) =>
          (
            await ctx.db
              .query("replays")
              .withIndex("by_expiresat", (q) => q.lt("expiresAt", Date.now()))
              .collect()
          ).length,
      ),
    );
  }
  return { left, widest };
}

test.each([100, 1_000])(
  "expired request rows arriving at a steady drawn rate of %i per sweep interval never accumulate",
  async (rate) => {
    await hegel.testAsync(async (tc) => {
      const { left, widest } = await steady(tc, rate);
      expect(left).toEqual(Array.from({ length: TICKS }, () => 0));
      // One execution reads and deletes one slice whatever the backlog; passes take the rest.
      expect(widest).toBeLessThanOrEqual(2 * 256 + 8);
    }, settings(4));
  },
);
