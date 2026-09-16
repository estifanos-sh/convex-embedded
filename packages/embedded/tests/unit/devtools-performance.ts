import { describe, expect, test } from "vitest";
import {
  emptyPerformance,
  hasApplicationProgress,
  PerformanceWindow,
} from "../../src/devtools/core/performance";
import type { EmbeddedRemoteEvent } from "../../src/runtime/events";

function remote(overrides: Partial<EmbeddedRemoteEvent> = {}): EmbeddedRemoteEvent {
  return {
    at: 0,
    attempt: 1,
    status: "idle",
    tick: {
      changedTables: [],
      pullAttempted: 0,
      pushAccepted: 0,
      pushAttempted: 0,
      pushConflicts: 0,
      pushFailed: 0,
      pushRebases: 0,
      received: 2,
      reconnected: false,
      pushed: 0,
      retainedRevisions: 0,
      rowsApplied: 0,
      sent: 1,
      storeJobs: 5,
      pending: { inflight: 1, mutations: 1, scope: 1, settlements: 1, uploads: 1 },
    },
    type: "remote",
    ...overrides,
  };
}

describe("bounded devtools performance window", () => {
  test("classifies transport-only ticks without treating received or sent as application progress", () => {
    expect(hasApplicationProgress(remote().tick!)).toBe(false);
    expect(hasApplicationProgress({ ...remote().tick!, pullSnapshots: 1 })).toBe(true);
    expect(hasApplicationProgress({ ...remote().tick!, pushAccepted: 1 })).toBe(true);
  });

  test("aggregates counters in the matching bucket", () => {
    const window = new PerformanceWindow();
    window.record(remote({ wakeCount: 3, localProgressWakeCount: 2 }), 60_001);
    window.record(remote({ status: "offline", error: "offline" }), 60_200);
    window.record(
      {
        at: 60_300,
        id: 1,
        kind: "mutation",
        name: "write",
        phase: "finish",
        status: "success",
        timing: {
          argsEncodeMs: 0,
          batchMs: 0,
          beginMs: 0,
          commitMs: 0,
          handlerMs: 0,
          mutationId: true,
          notifyMs: 0,
          prepareMs: 0,
          resultEncodeMs: 0,
          totalMs: 42,
        },
        type: "operation",
      },
      60_300,
    );
    const summary = window.read(60_300);
    expect(summary).toMatchObject({
      bucketCount: 1,
      buckets: [
        {
          startedAt: 60_000,
          wakeRequests: 3,
          localProgressWakeRequests: 2,
          ticks: 2,
          transportOnlyTicks: 2,
          errors: 1,
          offline: 1,
          queueDepthLast: 5,
          queueDepthMax: 5,
          mutationCount: 1,
          mutationDurationSumMs: 42,
          mutationDurationMaxMs: 42,
        },
      ],
    });
  });

  test("does not schedule work while recording or reading", () => {
    const window = new PerformanceWindow();
    const timeout = globalThis.setTimeout;
    const interval = globalThis.setInterval;
    const scheduledTimeout = () => {
      throw new Error("performance analytics must not schedule timers");
    };
    globalThis.setTimeout = scheduledTimeout as unknown as typeof setTimeout;
    globalThis.setInterval = scheduledTimeout as unknown as typeof setInterval;
    try {
      window.record(remote(), 1);
      window.read(1);
    } finally {
      globalThis.setTimeout = timeout;
      globalThis.setInterval = interval;
    }
  });

  test("keeps the current spike visible instead of collapsing it into totals", () => {
    const window = new PerformanceWindow();
    window.record(remote({ wakeCount: 1 }), 1);
    window.record(remote({ wakeCount: 7 }), 60_001);
    const buckets = window.read(60_001).buckets;
    expect(buckets.map((bucket) => bucket.wakeRequests)).toEqual([7, 1]);
  });

  test("retains current and two preceding buckets, including empty gaps", () => {
    const window = new PerformanceWindow();
    window.record(remote({ wakeCount: 1 }), 1);
    window.record(remote({ wakeCount: 2 }), 240_001);
    const buckets = window.read(240_001).buckets;
    expect(buckets.map((bucket) => [bucket.startedAt, bucket.wakeRequests])).toEqual([
      [240_000, 2],
      [180_000, 0],
      [120_000, 0],
    ]);
  });

  test("late events update retained buckets and old events are ignored", () => {
    const window = new PerformanceWindow();
    window.record(remote({ wakeCount: 1 }), 1);
    window.record(remote({ wakeCount: 2 }), 120_001);
    window.record(remote({ wakeCount: 3 }), 60_010);
    window.record(remote({ wakeCount: 4 }), 1);
    expect(window.read(120_010).buckets.map((bucket) => bucket.wakeRequests)).toEqual([2, 3, 5]);

    window.record(remote({ wakeCount: 6 }), 300_001);
    window.record(remote({ wakeCount: 7 }), 1);
    expect(window.read(300_010).buckets.map((bucket) => bucket.wakeRequests)).toEqual([6, 0, 0]);
  });

  test("clear and an inactive read preserve the exact empty state", () => {
    const window = new PerformanceWindow();
    const empty = window.read(1);
    expect(empty).toEqual(emptyPerformance());
    expect(window.read(2)).toBe(empty);
    window.record(remote(), 1);
    window.clear();
    const cleared = window.read(90_000);
    expect(cleared).toEqual(emptyPerformance());
    expect(window.read(90_001)).toBe(cleared);
  });

  test("keeps stable identity without a record or bucket-boundary rotation", () => {
    const window = new PerformanceWindow();
    window.record(remote(), 1);
    const first = window.read(1);
    expect(window.read(59_999)).toBe(first);
    expect(window.read(60_000)).not.toBe(first);
    const second = window.read(60_001);
    expect(window.read(60_002)).toBe(second);
  });

  test("has fixed cardinality and compact storage after many events and windows", () => {
    const window = new PerformanceWindow();
    for (let index = 0; index < 10_000; index++) {
      window.record(remote({ wakeCount: 1 }), index * 60_000);
    }
    const summary = window.read(9_999 * 60_000);
    expect(Object.keys(summary).length).toBe(Object.keys(emptyPerformance()).length);
    expect(JSON.stringify(summary).length).toBeLessThan(2_048);
    expect(summary.buckets).toHaveLength(3);
    expect((window as unknown as { buckets: unknown[] }).buckets).toHaveLength(3);
  });
});
