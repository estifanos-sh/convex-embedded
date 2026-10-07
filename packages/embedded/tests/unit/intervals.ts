import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { type End, type Interval, Intervals } from "../../src/runtime/intervals";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

const value = gs.integers({ minValue: 0, maxValue: 12 });
const key = gs.arrays(value, { minSize: 2, maxSize: 2 });

function end(tc: hegel.TestCase): End | undefined {
  if (tc.draw(gs.integers({ minValue: 0, maxValue: 4 })) === 0) return undefined;
  const full = tc.draw(key);
  return {
    key: full.slice(0, tc.draw(gs.integers({ minValue: 1, maxValue: 2 }))),
    side: tc.draw(gs.booleans()) ? 1 : -1,
  };
}

/**
 * A stab answers exactly the readers whose interval holds the key, whatever intervals were filed
 * and removed in whatever order: prefixes and full keys, open and closed ends, unbounded sides.
 */
test("a stab reaches exactly the readers whose interval holds the key", async () => {
  await hegel.testAsync((tc) => {
    const intervals = new Intervals<number>();
    const filed = new Map<number, { id: number; interval: Interval }>();
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 60 }));
    for (let step = 0; step < steps; step += 1) {
      const held = [...filed.keys()];
      if (held.length > 0 && tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) === 0) {
        const reader = held[tc.draw(gs.integers({ minValue: 0, maxValue: held.length - 1 }))] ?? 0;
        const entry = filed.get(reader);
        if (entry !== undefined) intervals.delete(entry.id, entry.interval);
        filed.delete(reader);
      } else {
        const interval = { lower: end(tc), upper: end(tc) };
        filed.set(step, { id: intervals.add(step, interval), interval });
      }
      expect(intervals.size).toBe(filed.size);
      const probe = tc.draw(key);
      const reached = new Set<number>();
      intervals.stab(probe, reached);
      const holding = [...filed]
        .filter(([, { interval }]) => Intervals.holds(interval, probe))
        .map(([reader]) => reader);
      expect([...reached].toSorted((a, b) => a - b)).toEqual(holding.toSorted((a, b) => a - b));
    }
  }, settings(200));
});

/** An end stands after a key exactly when its prefix sorts after the key's, or ties and it does. */
test("an end stands after a key by its prefix, then by its side", async () => {
  await hegel.testAsync((tc) => {
    const at = end(tc);
    const probe = tc.draw(key);
    if (at === undefined) return;
    const prefix = probe.slice(0, at.key.length);
    const order = at.key.findIndex((part, index) => part !== prefix[index]);
    const after =
      order === -1 ? at.side === 1 : (at.key[order] as number) > (prefix[order] as number);
    expect(Intervals.after(at, probe)).toBe(after);
  }, settings(200));
});

/**
 * A stab examines a logarithmic factor of the intervals filed plus those it reaches, however many
 * are filed and in whatever order: intervals filed in key order, the shape a list's pages take,
 * still leave a balanced tree, and a key past every interval but one reaches that one alone.
 */
test("a stab examines what it reaches times a logarithm of what is filed, as it scales", async () => {
  await new Scaling([Scaling.flat("intervals", 64, 128)], {
    slack: { ascending: 16, descending: 16 },
  }).run(4, (shape) => {
    const count = shape["intervals"] ?? 0;
    const filed = (order: readonly number[]) => {
      const intervals = new Intervals<number>();
      for (const at of order)
        intervals.add(at, {
          lower: { key: [2 * at], side: -1 },
          upper: { key: [2 * at], side: 1 },
        });
      return intervals;
    };
    const ascending = Array.from({ length: count }, (_, at) => at);
    const examined = (intervals: Intervals<number>, at: number) => {
      const reached = new Set<number>();
      const looked: number[] = [];
      intervals.stab([2 * at], reached, looked);
      expect([...reached]).toEqual([at]);
      expect(looked).toContain(at);
      return looked.length;
    };
    // Each order stabbed at its first, middle and last key: what the costliest of them examines.
    const costliest = (intervals: Intervals<number>) =>
      Math.max(...[0, Math.floor(count / 2), count - 1].map((at) => examined(intervals, at)));
    return {
      ascending: costliest(filed(ascending)),
      descending: costliest(filed(ascending.toReversed())),
    };
  });
});
