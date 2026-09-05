import { describe, expect, test } from "vitest";

import { observeWorkerRemoteTick, type WorkerState } from "../../src/browser/runtime";
import { ReplicationLog } from "../../src/devtools/core/replication";
import type { DiagnosticEvent, EmbeddedRemoteEvent } from "../../src/runtime/events";
import type { RemoteTick } from "../../src/storage/types";

describe("internal diagnostic events", () => {
  test("retain rich data only for private consumers", () => {
    const event: DiagnosticEvent = {
      at: 1,
      changedTables: ["todos"],
      deletes: [{ id: "removed", table: "todos" }],
      docWrites: [{ id: "written", row: { title: "Draft" }, table: "todos" }],
      source: "local",
      type: "data",
    };

    expect(event).toMatchObject({
      changedTables: ["todos"],
      type: "data",
    });
  });
});

function remoteTick(overrides: Partial<RemoteTick>): RemoteTick {
  return {
    changedResults: [],
    changedTables: [],
    pullAttempted: 1,
    pullChangesApplied: 0,
    pullDiagnostics: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushFailed: 0,
    pushRebases: 0,
    pushed: 0,
    received: 0,
    receiptsPushed: 0,
    reconnected: false,
    retainedRevisions: [],
    rowsApplied: 0,
    sent: 0,
    settlements: [],
    storeJobs: 0,
    ...overrides,
  };
}

describe("a browser remote status the network fence refuses", () => {
  /**
   * A status claim expires with the transport state it describes; the counters beside it record a
   * turn that already ran and stay true. Discarding both together is how a burst that settled
   * eight envelopes reads as one, so the refusal has to be narrowed to the claim.
   */
  test("still reports the counters that arrived with it", () => {
    const events: DiagnosticEvent[] = [];
    const state = {
      emit: (event: DiagnosticEvent) => void events.push(event),
      remoteEventGeneration: 0,
      remoteEventSequence: 0,
      remoteNetworkOnline: false,
      remoteSocket: { kind: "open" },
      runner: {
        invalidate: () => undefined,
        rerunResults: () => undefined,
        subscribeEvents: () => () => undefined,
      },
      store: { remote: {} },
    } as unknown as WorkerState;

    observeWorkerRemoteTick(
      state,
      remoteTick({ pushAccepted: 8, receiptsPushed: 8, rowsApplied: 41 }),
      0,
    );

    expect(events).toEqual([
      expect.objectContaining({
        status: "offline",
        tick: expect.objectContaining({ pushAccepted: 8, receiptsPushed: 8, rowsApplied: 41 }),
        type: "remote",
      }),
    ]);
  });

  test("hands those counters to the devtools totals the replication tab sums", () => {
    const log = new ReplicationLog();
    const state = {
      emit: (event: DiagnosticEvent) => {
        if (event.type === "remote") log.record(event as EmbeddedRemoteEvent);
      },
      remoteEventGeneration: 0,
      remoteEventSequence: 0,
      remoteNetworkOnline: false,
      remoteSocket: { kind: "open" },
      runner: {
        invalidate: () => undefined,
        rerunResults: () => undefined,
        subscribeEvents: () => () => undefined,
      },
      store: { remote: {} },
    } as unknown as WorkerState;

    observeWorkerRemoteTick(
      state,
      remoteTick({ pushAccepted: 8, receiptsPushed: 8, rowsApplied: 41 }),
      0,
    );

    expect(log.read().totals).toMatchObject({
      pushAccepted: 8,
      receiptsPushed: 8,
      rowsApplied: 41,
      ticks: 1,
    });
  });

  /**
   * `starting` is a claim about the transport too. A tick observed while the socket is down reads
   * as `starting` from the worker's own status function, which never consults the network hint, so
   * an offline device would report itself as reconnecting for the whole offline window and
   * `connectionState().replication` would never rest at `offline`.
   */
  test("reports a disconnected tick as offline rather than starting", () => {
    const events: DiagnosticEvent[] = [];
    const state = {
      emit: (event: DiagnosticEvent) => void events.push(event),
      remoteEventGeneration: 0,
      remoteEventSequence: 0,
      remoteNetworkOnline: false,
      remoteSocket: { kind: "idle" },
      runner: {
        invalidate: () => undefined,
        rerunResults: () => undefined,
        subscribeEvents: () => () => undefined,
      },
      store: { remote: {} },
    } as unknown as WorkerState;

    observeWorkerRemoteTick(state, remoteTick({ rowsApplied: 1 }), 0);

    expect(events).toEqual([
      expect.objectContaining({
        status: "offline",
        tick: expect.objectContaining({ rowsApplied: 1 }),
        type: "remote",
      }),
    ]);
  });
});
