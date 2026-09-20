import { describe, expect, test } from "vitest";

import {
  mergeTailCell,
  mergeTailDepth,
  mergeView,
  type EmbeddedDevtoolsMergeField,
} from "../../src/devtools/core/merge";
import { ReplicationLog } from "../../src/devtools/core/replication";
import { mergeEffectCounts } from "../../src/runtime/devtools";
import type { Attributes, Span } from "../../src/runtime/trace";
import type { MergeEffectPage } from "../../src/storage/types";

function remoteTick(at: number, attributes: Attributes): Span {
  return {
    id: `remote:${at}`,
    name: "remote.tick",
    start: at,
    end: at + 1,
    attributes: { attempt: 1, "pull.attempted": 1, ...attributes },
    events: [],
  };
}

/**
 * A backlog is only a lane claim if the same mutations are still in front. The tick counters carry
 * a count, never an identity, so neither progress nor its absence can be read off the pending number
 * alone: a falling count and a queued push are progress, and a flat count without a settlement is
 * a state the current tick cannot tell apart from churn.
 */
describe("a queued mutation backlog", () => {
  test("raises no alert while the queued count falls and pushes settle", () => {
    const log = new ReplicationLog();
    log.record(remoteTick(1, { "pending.mutations": 4 }));
    log.record(remoteTick(2, { "pending.mutations": 4 }));
    log.record(remoteTick(3, { "pending.mutations": 3, "push.accepted": 1 }));

    expect(log.read().alerts).toEqual([]);
  });

  test("never claims a pinned lane without an identity, even when nothing settles", () => {
    const log = new ReplicationLog();
    log.record(remoteTick(1, { "pending.mutations": 5 }));
    log.record(remoteTick(2, { "pending.mutations": 5 }));
    log.record(remoteTick(3, { "pending.mutations": 5 }));

    expect(log.read().alerts).toEqual([]);
  });

  test("keys every retained event by a distinct ordinal for the table and detail to share", () => {
    const log = new ReplicationLog();
    log.record(remoteTick(1, {}));
    log.record(remoteTick(2, {}));
    log.record(remoteTick(3, {}));

    const ordinals = log.read().events.map((event) => event.ordinal);
    expect(new Set(ordinals).size).toBe(ordinals.length);
  });
});

describe("the replication log reads remote spans", () => {
  test("sums tick counters, keeps the push round-trip maximum, and counts conflict events", () => {
    const log = new ReplicationLog();
    log.record(remoteTick(1, { "push.accepted": 8, rows_applied: 41, "hosted.push_ms_max": 30 }));
    log.record({
      ...remoteTick(2, { "push.accepted": 1, "hosted.push_ms_max": 12 }),
      events: [
        { name: "conflict", at: 2, attributes: { table: "documents", id: "d1", rev: "r1" } },
        { name: "settled", at: 2, attributes: { mutation: "m1", outcome: "accepted" } },
      ],
    });
    log.record({
      id: "remote:3",
      name: "remote.retry",
      start: 3,
      end: 4,
      attributes: { attempt: 2 },
      events: [],
      error: "socket closed",
    });

    const view = log.read();
    expect(view.totals).toMatchObject({
      "push.accepted": 9,
      rows_applied: 41,
      "hosted.push_ms_max": 30,
      conflicts: 1,
      ticks: 2,
    });
    expect(view.conflicts).toEqual([{ at: 2, id: "d1", rev: "r1", table: "documents" }]);
    expect(view.alerts.map((alert) => alert.kind)).toEqual(["retained-revisions", "remote-error"]);
    expect(view.latest?.span.name).toBe("remote.retry");
  });

  test("an accepted push followed by a failed one is the alarm, a healthy tick after an error clears it", () => {
    const log = new ReplicationLog();
    log.record({ ...remoteTick(1, {}), error: "offline" });
    log.record(remoteTick(2, { "push.accepted": 1 }));
    log.record(remoteTick(3, { "push.failed": 1, "push.rebases": 2, "pull.diagnostics": 1 }));

    expect(log.read().alerts.map((alert) => [alert.kind, alert.count])).toEqual([
      ["push-accepted-then-failed", 1],
      ["pull-blocked", 1],
      ["push-rebasing", 2],
    ]);
    log.clear();
    expect(log.read().events).toEqual([]);
  });
});

function effectPageService(
  read: () => Promise<MergeEffectPage>,
): Parameters<typeof mergeEffectCounts>[0] {
  return { merge: { effect: { page: { read } } } } as unknown as Parameters<
    typeof mergeEffectCounts
  >[0];
}

describe("the devtools effect-page read", () => {
  test("names the failure instead of reporting a truncated page", async () => {
    const counts = await mergeEffectCounts(
      effectPageService(() => Promise.reject(new Error("store closed"))),
      "documents",
      "row-1",
      "body",
      0,
      undefined,
    );

    expect(counts.effectRead).toEqual({ status: "unavailable", error: "store closed" });
  });

  test("flags truncation only when the page cap cut the read short", async () => {
    const counts = await mergeEffectCounts(
      effectPageService(() => Promise.resolve({ entries: [], isDone: false })),
      "documents",
      "row-1",
      "body",
      0,
      undefined,
    );

    expect(counts.effectRead).toEqual({ status: "truncated" });
  });

  test("marks a full read complete", async () => {
    const counts = await mergeEffectCounts(
      effectPageService(() => Promise.resolve({ entries: [], isDone: true })),
      "documents",
      "row-1",
      "body",
      0,
      undefined,
    );

    expect(counts.effectRead).toEqual({ status: "complete" });
  });
});

function mergeField(overrides: Partial<EmbeddedDevtoolsMergeField>): EmbeddedDevtoolsMergeField {
  return {
    table: "documents",
    rowId: "row-1",
    field: "body",
    kind: "text",
    epoch: 0,
    version: 1,
    effectRead: { status: "complete" },
    effects: [],
    pending: 3,
    rejected: 1,
    tail: 3,
    tailBytes: 48,
    ...overrides,
  };
}

describe("the merge tail readout", () => {
  test("renders a failed read as unavailable with its reason, not as a truncated count", () => {
    const field = mergeField({ effectRead: { status: "unavailable", error: "store closed" } });

    expect(mergeTailCell(field)).toBe("unavailable");
    expect(mergeTailDepth(field)).toBe("unavailable: store closed");
    expect(mergeTailDepth(field)).not.toContain("page cap reached");
  });

  test("marks a truncated read with the page-cap lower bound", () => {
    const field = mergeField({ effectRead: { status: "truncated" } });

    expect(mergeTailCell(field)).toBe("3+");
    expect(mergeTailDepth(field)).toBe("3+ (page cap reached)");
  });

  test("renders a complete read as the exact count", () => {
    const field = mergeField({});

    expect(mergeTailCell(field)).toBe("3");
    expect(mergeTailDepth(field)).toBe("3");
  });
});

/**
 * Fold history was inferred by diffing two sampled snapshots, which cannot represent durable fold
 * events. The only fold source is server-side compaction, so the view carries fields alone.
 */
describe("the merge devtools view", () => {
  test("carries field diagnostics and unavailability, with no inferred fold history", () => {
    expect(mergeView([])).toEqual({ fields: [], unavailable: expect.any(Array) });
  });
});
