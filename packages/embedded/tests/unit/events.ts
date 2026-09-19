import { describe, expect, test } from "vitest";

import { observeWorkerRemoteTick, type WorkerState } from "../../src/browser/runtime";
import { ReplicationLog } from "../../src/devtools/core/replication";
import type { DiagnosticEvent } from "../../src/runtime/events";
import type { RemoteTick } from "../../src/storage/types";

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
    reconnected: false,
    retainedRevisions: [],
    rowsApplied: 0,
    sent: 0,
    settlements: [],
    storeJobs: 0,
    storeWaitMs: 0,
    turnMs: 0,
    pushHostedMsMax: 0,
    receiveMs: 0,
    settleMs: 0,
    dispatchMs: 0,
    planMs: 0,
    pageWriteMs: 0,
    hostedWaitMs: 0,
    ...overrides,
  };
}

function offlineWorker(
  emit: (event: DiagnosticEvent) => void,
  remoteSocket: WorkerState["remoteSocket"],
): WorkerState {
  return {
    emit,
    remoteEventGeneration: 0,
    remoteEventSequence: 0,
    remoteNetworkOnline: false,
    remoteSocket,
    runner: {
      local: { configured: false },
      invalidate: () => undefined,
      rerun: () => undefined,
      events: { subscribe: () => () => undefined },
    },
    store: { remote: {} },
  } as unknown as WorkerState;
}

describe("a browser remote status the network fence refuses", () => {
  /**
   * A status claim expires with the transport state it describes; the counters beside it record a
   * turn that already ran and stay true. Discarding both together is how a burst that settled
   * eight envelopes reads as one, so the refusal has to be narrowed to the claim.
   */
  test("still reports the counters that arrived with it", () => {
    const events: DiagnosticEvent[] = [];
    const state = offlineWorker((event) => void events.push(event), { kind: "open" });

    observeWorkerRemoteTick(state, remoteTick({ pushAccepted: 8, rowsApplied: 41 }), 0);

    expect(events).toEqual([
      expect.objectContaining({
        status: "offline",
        tick: expect.objectContaining({ pushAccepted: 8, rowsApplied: 41 }),
        type: "remote",
      }),
    ]);
  });

  test("hands those counters to the devtools totals the replication tab sums", () => {
    const log = new ReplicationLog();
    const state = offlineWorker(
      (event) => {
        if (event.type === "remote") log.record(event);
      },
      { kind: "open" },
    );

    observeWorkerRemoteTick(state, remoteTick({ pushAccepted: 8, rowsApplied: 41 }), 0);

    expect(log.read().totals).toMatchObject({
      pushAccepted: 8,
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
    const state = offlineWorker((event) => void events.push(event), { kind: "idle" });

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
