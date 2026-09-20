import { describe, expect, test } from "vitest";
import { emptyPerformance, PerformanceWindow, progress } from "../../src/devtools/core/performance";
import type { Attributes, Span } from "../../src/runtime/trace";

function tick(at: number, attributes: Attributes = {}, error?: string): Span {
  return {
    id: `remote:${at}`,
    name: "remote.tick",
    start: at,
    end: at,
    attributes: {
      "pending.inflight": 1,
      "pending.mutations": 1,
      "pending.scope": 1,
      "pending.settlements": 1,
      "pending.uploads": 1,
      ...attributes,
    },
    events: [],
    ...(error === undefined ? {} : { error }),
  };
}

function mutation(start: number, end: number, error?: string): Span {
  return {
    id: `client:${start}`,
    name: "client.mutation",
    start,
    end,
    attributes: { function: "documents:write" },
    events: [],
    ...(error === undefined ? {} : { error }),
  };
}

describe("bounded devtools performance window", () => {
  test("classifies transport-only ticks without treating received or sent as application progress", () => {
    expect(progress(tick(0, { sent: 1, received: 2 }))).toBe(false);
    expect(progress(tick(0, { "pull.snapshots": 1 }))).toBe(true);
    expect(progress(tick(0, { "push.accepted": 1 }))).toBe(true);
    expect(progress({ ...tick(0), events: [{ name: "conflict", at: 0, attributes: {} }] })).toBe(
      true,
    );
  });

  test("aggregates counters in the matching bucket", () => {
    const window = new PerformanceWindow();
    window.record(tick(60_001, { wake_count: 3 }), 60_001);
    window.record(tick(60_200, {}, "offline"), 60_200);
    window.record(mutation(60_258, 60_300), 60_300);
    window.record(mutation(60_301, 60_310, "rejected"), 60_310);
    window.record({ ...mutation(60_320, 60_330), end: undefined }, 60_330);

    const view = window.read(60_400);
    expect(view.bucketCount).toBe(1);
    expect(view.currentBucketAgeMs).toBe(400);
    expect(view.buckets[0]).toMatchObject({
      startedAt: 60_000,
      wakeRequests: 3,
      ticks: 2,
      transportOnlyTicks: 2,
      errors: 1,
      queueDepthLast: 5,
      queueDepthMax: 5,
      queueDepthSum: 10,
      mutationCount: 2,
      mutationErrors: 1,
      mutationDurationSumMs: 51,
      mutationDurationMaxMs: 42,
    });
  });

  test("keeps at most three buckets and rotates on read", () => {
    const window = new PerformanceWindow();
    window.record(tick(0), 0);
    window.record(tick(60_000), 60_000);
    window.record(tick(120_000), 120_000);
    window.record(tick(180_000), 180_000);
    expect(window.read(180_000).buckets.map((bucket) => bucket.startedAt)).toEqual([
      180_000, 120_000, 60_000,
    ]);

    expect(window.read(240_000).buckets.map((bucket) => bucket.startedAt)).toEqual([
      240_000, 180_000, 120_000,
    ]);
    expect(window.read(600_000).buckets.map((bucket) => bucket.ticks)).toEqual([0, 0, 0]);
  });

  test("returns the same view until a new record or a bucket boundary", () => {
    const window = new PerformanceWindow();
    expect(window.read(5)).toEqual(emptyPerformance());
    window.record(tick(10), 10);
    const first = window.read(20);
    expect(window.read(30)).toBe(first);
    window.record(tick(40), 40);
    expect(window.read(50)).not.toBe(first);
    window.clear();
    expect(window.read(60)).toEqual(emptyPerformance());
  });
});
