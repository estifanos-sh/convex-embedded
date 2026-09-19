import { describe, expect, test } from "vitest";

import {
  mergeTailCell,
  mergeTailDepth,
  mergeView,
  type EmbeddedDevtoolsMergeField,
} from "../../src/devtools/core/merge";
import { ReplicationLog } from "../../src/devtools/core/replication";
import { mergeEffectCounts } from "../../src/runtime/devtools";
import type { EmbeddedRemoteEvent } from "../../src/runtime/events";
import type { MergeEffectPage } from "../../src/storage/types";

type Tick = NonNullable<EmbeddedRemoteEvent["tick"]>;
type Pending = NonNullable<Tick["pending"]>;

function pending(mutations: number): Pending {
  return { inflight: 0, mutations, scope: 0, settlements: 0, uploads: 0 };
}

function tick(overrides: Partial<Tick>): Tick {
  return {
    changedTables: [],
    pullAttempted: 1,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushFailed: 0,
    pushRebases: 0,
    pushed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: 0,
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
    ...overrides,
  };
}

function remoteEvent(at: number, overrides: Partial<Tick>): EmbeddedRemoteEvent {
  return { at, attempt: 1, status: "tick", tick: tick(overrides), type: "remote" };
}

/**
 * A backlog is only a lane claim if the same mutations are still in front. The tick counters carry
 * a count, never an identity, so neither progress nor its absence can be read off the pending number
 * alone: a falling count and a settling push are progress, and a flat count without a settlement is
 * a state the current tick cannot tell apart from churn.
 */
describe("a queued mutation backlog", () => {
  test("raises no alert while the queued count falls and pushes settle", () => {
    const log = new ReplicationLog();
    log.record(remoteEvent(1, { pending: pending(4) }));
    log.record(remoteEvent(2, { pending: pending(4) }));
    log.record(remoteEvent(3, { pending: pending(3), pushAccepted: 1, pushed: 1 }));

    expect(log.read().alerts).toEqual([]);
  });

  test("never claims a pinned lane without an identity, even when nothing settles", () => {
    const log = new ReplicationLog();
    log.record(remoteEvent(1, { pending: pending(5) }));
    log.record(remoteEvent(2, { pending: pending(5) }));
    log.record(remoteEvent(3, { pending: pending(5) }));

    expect(log.read().alerts).toEqual([]);
  });

  test("keys every retained event by a distinct ordinal for the table and detail to share", () => {
    const log = new ReplicationLog();
    log.record(remoteEvent(1, {}));
    log.record(remoteEvent(2, {}));
    log.record(remoteEvent(3, {}));

    const ordinals = log.read().events.map((event) => event.ordinal);
    expect(new Set(ordinals).size).toBe(ordinals.length);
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
