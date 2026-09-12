import { describe, expect, test } from "vitest";

import { ReplicationLog } from "../../src/devtools/core/replication";
import type { EmbeddedRemoteEvent } from "../../src/runtime/events";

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
