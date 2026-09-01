import { describe, expect, test, vi } from "vitest";

import { startRemoteLoop } from "../../src/runtime/replicate";
import type { DiagnosticEvent as EmbeddedEvent } from "../../src/runtime/events";
import type { Runner } from "../../src/runtime/runner";
import type { RemoteSurface, RemoteTick } from "../../src/storage/types";

const RETIRED_MESSAGE =
  "remote client retired: embedded:push failed: Embedded remote client has been permanently retired.";

function emptyTick(): RemoteTick {
  return {
    changedResults: [],
    changedTables: [],
    pullAttempted: 0,
    pullDiagnostics: 0,
    pullChangesApplied: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushRebases: 0,
    pushed: 0,
    pushFailed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: [],
    settlements: [],
    rowsApplied: 0,
    sent: 0,
    receiptsPushed: 0,
    storeJobs: 0,
  };
}

const idleRunner = { subscribeEvents: () => () => undefined } as unknown as Runner;

const noopIdentity = async (): Promise<void> => undefined;

const emptyPending = {
  inflight: 0,
  mutations: 0,
  scope: 0,
  settlements: 0,
  uploads: 0,
} as const;

describe("node remote loop status", () => {
  test("reports idle when a productive native turn drains every pending lane", async () => {
    const events: EmbeddedEvent[] = [];
    const remote = {
      pull: async () => ({
        ...emptyTick(),
        pending: emptyPending,
        pullAttempted: 1,
        pullSnapshots: 1,
        received: 1,
        rowsApplied: 3,
      }),
    } as unknown as RemoteSurface;

    const { stop } = startRemoteLoop(remote, idleRunner, noopIdentity, (event) =>
      events.push(event),
    );
    await vi.waitFor(() => {
      expect(events).toContainEqual(
        expect.objectContaining({
          status: "idle",
          tick: expect.objectContaining({ pending: emptyPending }),
          type: "remote",
        }),
      );
    });
    stop();
  });
});

describe("node remote loop client retirement", () => {
  test("rotates a retired client once with a fresh id, then resumes", async () => {
    const events: EmbeddedEvent[] = [];
    let clientId = "client_0";
    let retired = true;
    let pulls = 0;
    let rotations = 0;
    const remote = {
      pull: async () => {
        pulls += 1;
        if (retired) throw new Error(RETIRED_MESSAGE);
        return emptyTick();
      },
    } as unknown as RemoteSurface;

    const { stop } = startRemoteLoop(
      remote,
      idleRunner,
      noopIdentity,
      (event) => events.push(event),
      async () => {
        rotations += 1;
        clientId = `client_${rotations}`;
        retired = false;
      },
    );
    await vi.waitFor(() => {
      expect(rotations).toBe(1);
      expect(pulls).toBeGreaterThanOrEqual(2);
    });
    stop();

    expect(clientId).toBe("client_1");
    expect(events).toContainEqual(
      expect.objectContaining({
        error: expect.stringContaining("retired"),
        status: "error",
        type: "remote",
      }),
    );
  });

  test("trips the breaker on the fourth rapid retirement and stops rotating", async () => {
    const events: EmbeddedEvent[] = [];
    let rotations = 0;
    const remote = {
      pull: async () => {
        throw new Error(RETIRED_MESSAGE);
      },
    } as unknown as RemoteSurface;

    const { stop } = startRemoteLoop(
      remote,
      idleRunner,
      noopIdentity,
      (event) => events.push(event),
      async () => {
        rotations += 1;
      },
    );
    const retirementsSeen = (): number =>
      events.filter(
        (event) =>
          event.type === "remote" &&
          event.status === "error" &&
          typeof event.error === "string" &&
          event.error.includes("retired"),
      ).length;
    await vi.waitFor(() => expect(retirementsSeen()).toBe(4));
    stop();

    expect(rotations).toBe(3);
    const retirementSignals = events.filter(
      (event) =>
        event.type === "remote" &&
        event.status === "error" &&
        typeof event.error === "string" &&
        event.error.includes("retired"),
    );
    expect(retirementSignals.length).toBe(4);
  });
});
