import { describe, expect, test } from "vitest";

import type { DiagnosticEvent as EmbeddedEvent } from "../../src/runtime/events";
import {
  createRemoteTransport,
  ensureWorkerRemoteStarted,
  observeWorkerRemoteTick,
  rotateRetiredClient,
  startWorkerRemoteLoop,
  stopWorkerRemote,
  writeWorkerRemoteConnection,
  writeWorkerRemoteNetwork,
  type WorkerState,
} from "../../src/browser/runtime";
import { LaneWork, type StoreRecovery } from "../../src/browser/recovery";
import type { Runner } from "../../src/runtime/runner";
import { remotePendingIsEmpty } from "../../src/runtime/rev";
import type { RemotePending, RemoteTick } from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";
import { withScriptedSocketServer } from "../testkit/socket";
import { createRecordingIngress, type RecordingIngress } from "../testkit/ingress";

const tick = (overrides: Partial<RemoteTick>): RemoteTick => ({
  changedResults: [],
  changedTables: [],
  pullAttempted: 1,
  pullDiagnostics: 0,
  pullChangesApplied: 0,
  pullSnapshots: 0,
  pending: {
    inflight: 0,
    mutations: 0,
    scope: 0,
    settlements: 0,
    uploads: 0,
  },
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
  ...overrides,
});

const EMPTY_PENDING: RemotePending = {
  inflight: 0,
  mutations: 0,
  scope: 0,
  settlements: 0,
  uploads: 0,
};

const OWED_PENDING: RemotePending = { ...EMPTY_PENDING, scope: 1 };

/** A worker state carrying only what the remote loop and the actor observer read. */
function workerState(
  overrides: {
    emit?: (event: EmbeddedEvent) => void;
    pull?: (localProgress: boolean) => Promise<RemoteTick>;
    connected?: boolean;
    remoteEventGeneration?: number;
    remoteNetworkOnline?: boolean;
  } = {},
): WorkerState {
  return {
    emit: overrides.emit ?? (() => undefined),
    remoteEventGeneration: overrides.remoteEventGeneration ?? 0,
    remoteEventSequence: 0,
    remoteNetworkOnline: overrides.remoteNetworkOnline ?? true,
    remoteSocket: (overrides.connected ?? true) ? { kind: "open" } : { kind: "idle" },
    runner: {
      invalidate: () => undefined,
      rerunResults: () => undefined,
      subscribeEvents: () => () => undefined,
    },
    store: {
      remote: {
        close: async () => undefined,
        start: async () => undefined,
        pull: overrides.pull ?? (async () => tick({ pullAttempted: 0 })),
        doc: { push: () => Promise.reject(new Error("worker remote double does not push")) },
        identity: () => Promise.reject(new Error("worker remote double has no identity")),
        scope: { write: async () => undefined },
      },
    },
  } as unknown as WorkerState;
}

/** A recovery controller that records only the lane signals a test asserts on. */
function recoveryDouble(record: {
  arms: string[];
  disarms: string[];
  progress?: (string | undefined)[];
}): StoreRecovery {
  return {
    arm: (lane: string) => {
      record.arms.push(lane);
      return () => record.disarms.push(lane);
    },
    get remoteGeneration() {
      return 0;
    },
    onRemoteActive: () => undefined,
    onRemoteIdle: () => undefined,
    onRemoteSettled: () => undefined,
    progress: (_generation?: number, lane?: string) => void record.progress?.push(lane),
  } as unknown as StoreRecovery;
}

/**
 * A transport wired to a recording ingress, plus a signal for the moment it gives up on its
 * connection.
 *
 * `disconnected` is the transport's own `onConnectionChange` edge, which is the one deterministic
 * point at which a refused frame has landed and the socket has been torn down for it.
 */
function createTestTransport(ingress: RecordingIngress) {
  let announce: (() => void) | undefined;
  const disconnected = new Promise<void>((resolve) => {
    announce = resolve;
  });
  const transport = createRemoteTransport(
    30_000,
    () => undefined,
    ingress,
    () => undefined,
    async () => ({ storageId: "" }),
    () => undefined,
    () => undefined,
    (connected: boolean) => {
      if (!connected) announce?.();
    },
  );
  return Object.assign(transport, { disconnected });
}

describe("remote transport over a real websocket", () => {
  test("hands every server frame to the actor's ingress", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      connection.send('{"type":"Ping","n":1}');
      connection.send('{"type":"Ping","n":2}');

      await expect(ingress.settled(2)).resolves.toEqual([
        { kind: "frame", message: '{"type":"Ping","n":1}' },
        { kind: "frame", message: '{"type":"Ping","n":2}' },
      ]);
      await transport.close();
    });
  });

  // Every close the transport issues goes through `WebSocket.close`, which throws
  // `InvalidAccessError` for the reserved range. A fake that accepted any number certified 1009 as
  // correct three times over, so the code the transport actually chooses is asserted here against
  // the socket that enforces the rule.
  test("closes with a code the real socket accepts when the ingress refuses a frame", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);
      ingress.refuse();

      connection.send('{"type":"Ping","n":1}');

      await transport.disconnected;
      await expect(ingress.settled(1)).resolves.toEqual([
        { kind: "closed", reason: "websocket transport input limit exceeded" },
      ]);
      const close = await connection.closed();
      expect(close).toEqual({ code: 4009, reason: "invalid server message" });
      expect(new TextEncoder().encode(close.reason).byteLength).toBeLessThanOrEqual(123);
    });
  });

  test("reconnects after a refusal and feeds the ingress again", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);
      ingress.refuse();
      connection.send('{"type":"Ping","n":1}');
      await transport.disconnected;

      const restored = createRecordingIngress();
      const reconnected = createTestTransport(restored);
      await reconnected.connect({ url: server.url });
      (await server.connection(1)).send('{"type":"Ping","n":4}');

      await expect(restored.settled(1)).resolves.toEqual([
        { kind: "frame", message: '{"type":"Ping","n":4}' },
      ]);
      await reconnected.close();
    });
  });

  test("puts what it sends on the wire", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(createRecordingIngress());
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      await transport.send({ message: '{"type":"Connect"}' });

      expect(await connection.waitForReceived(1)).toEqual(['{"type":"Connect"}']);
      await transport.close();
    });
  });

  test("refuses to send once the connection is gone", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      connection.terminate(4_100, "deployment restarted");
      await expect(ingress.settled(1)).resolves.toEqual([
        { kind: "closed", reason: "deployment restarted" },
      ]);

      await expect(transport.send({ message: '{"type":"Ping"}' })).rejects.toThrow(
        /websocket is not connected/,
      );
    });
  });

  // The fake never fired `onclose` at all, so a server-initiated drop and the reconnect after it
  // were both unreachable from this file.
  test("recovers a working connection after the server drops it", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url });
      (await server.connection(0)).terminate(4_100, "deployment restarted");
      await expect(ingress.settled(1)).resolves.toEqual([
        { kind: "closed", reason: "deployment restarted" },
      ]);

      await transport.connect({ url: server.url });
      const replacement = await server.connection(1);
      await transport.send({ message: '{"type":"Connect"}' });
      expect(await replacement.waitForReceived(1)).toEqual(['{"type":"Connect"}']);

      replacement.send('{"type":"Transition","modifications":[]}');
      await expect(ingress.settled(2)).resolves.toEqual([
        { kind: "closed", reason: "deployment restarted" },
        { kind: "frame", message: '{"type":"Transition","modifications":[]}' },
      ]);
      await transport.close();
    });
  });

  test("delivers an armed wake to the ingress", async () => {
    const ingress = createRecordingIngress();
    const transport = createTestTransport(ingress);

    transport.armWake({ delayMs: 1 });

    await expect(ingress.settled(1)).resolves.toEqual([{ kind: "wake" }]);
  });

  test("reports a connect failure rather than hanging when nothing is listening", async () => {
    const server = await (async () => {
      let captured = "";
      await withScriptedSocketServer(async (running) => {
        captured = running.url;
      });
      return captured;
    })();

    const transport = createTestTransport(createRecordingIngress());
    await expect(transport.connect({ url: server })).rejects.toThrow();
  });
});

describe("remote tick activity", () => {
  test("every authoritative pending lane blocks convergence", () => {
    const empty = tick({}).pending!;
    expect(remotePendingIsEmpty(empty)).toBe(true);
    expect(remotePendingIsEmpty(undefined)).toBe(false);
    for (const lane of Object.keys(empty) as Array<keyof typeof empty>) {
      expect(remotePendingIsEmpty({ ...empty, [lane]: 1 })).toBe(false);
    }
  });

  test("late socket events cannot mutate a newer remote generation", () => {
    const events: EmbeddedEvent[] = [];
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteEventGeneration: 2,
      remoteEventSequence: 0,
      remoteNetworkOnline: true,
      remoteSocket: { kind: "open" },
    } as unknown as WorkerState;

    writeWorkerRemoteConnection(state, false, 1);
    expect(state.remoteSocket).toEqual({ kind: "open" });
    expect(events).toEqual([]);

    writeWorkerRemoteConnection(state, false, 2);
    expect(state.remoteSocket).toEqual({ kind: "idle" });
    expect(events.at(-1)).toMatchObject({ generation: 2, sequence: 1, status: "offline" });
  });

  test("network loss invalidates and breaks the active socket before reconnect wake", () => {
    const events: EmbeddedEvent[] = [];
    let closes = 0;
    const wakes: boolean[] = [];
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteNetworkOnline: true,
      remoteSocket: { kind: "open" },
      remoteTransport: { close: async () => void (closes += 1) },
      remoteWake: (immediate: boolean) => void wakes.push(immediate),
    } as unknown as WorkerState;

    writeWorkerRemoteNetwork(state, false);
    writeWorkerRemoteNetwork(state, true);

    expect(closes).toBe(1);
    expect(state.remoteSocket).toEqual({ kind: "invalidated", refusedSocket: false });
    expect(wakes).toEqual([false, true]);
    expect(events).toEqual([
      expect.objectContaining({ status: "offline", type: "remote" }),
      expect.objectContaining({ status: "starting", type: "remote" }),
    ]);
  });

  test("defers a startup transport break until the actor wake exists", () => {
    const events: EmbeddedEvent[] = [];
    let closes = 0;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteTransport: { close: async () => void (closes += 1) },
    } as unknown as WorkerState;

    writeWorkerRemoteNetwork(state, false);
    writeWorkerRemoteNetwork(state, true);

    expect(closes).toBe(0);
    expect(state.remoteSocket).toEqual({ kind: "invalidated", refusedSocket: false });
    expect(events.at(-1)).toMatchObject({ status: "starting", type: "remote" });
  });

  test("repeated stale connection callbacks do not churn socket close while offline", () => {
    let closes = 0;
    const state = {
      remoteEventGeneration: 4,
      remoteNetworkOnline: true,
      remoteTransport: { close: async () => void (closes += 1) },
      remoteWake: () => undefined,
    } as unknown as WorkerState;

    writeWorkerRemoteNetwork(state, false);
    writeWorkerRemoteConnection(state, true, 4);
    writeWorkerRemoteConnection(state, true, 4);

    expect(closes).toBe(1);
    expect(state.remoteSocket).toEqual({ kind: "invalidated", refusedSocket: true });
  });
});

describe("the resident actor's observer", () => {
  test("carries the authoritative pending snapshot the worker reports idle from", () => {
    const state = workerState({});

    observeWorkerRemoteTick(state, tick({ connected: true, pullAttempted: 0 }), 0);

    expect(state.remotePending).toEqual(EMPTY_PENDING);
    expect(state.remoteEvent).toMatchObject({ status: "idle", type: "remote" });
  });

  test("reports a tick against a disconnected transport as starting, never idle", () => {
    const state = workerState({ connected: false });

    observeWorkerRemoteTick(state, tick({ pullAttempted: 0 }), 0);

    expect(state.remoteEvent).toMatchObject({ status: "starting", type: "remote" });
  });

  test("a superseded incarnation's tick reaches neither the projection nor the event stream", () => {
    const invalidated: string[][] = [];
    const state = workerState({ remoteEventGeneration: 3 });
    state.runner = {
      invalidate: (tables: string[]) => invalidated.push(tables),
      rerunResults: () => undefined,
      subscribeEvents: () => () => undefined,
    } as unknown as Runner;

    observeWorkerRemoteTick(state, tick({ changedTables: ["documents"] }), 2);

    expect(invalidated).toEqual([]);
    expect(state.remoteEvent).toBeUndefined();
  });

  test("holds the pull lane only while the actor's own pending owes scope work", () => {
    const arms: string[] = [];
    const disarms: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble({ arms, disarms });
    state.remotePullWork = new LaneWork(() => state.recovery, "pull");

    observeWorkerRemoteTick(state, tick({ pending: OWED_PENDING, received: 1 }), 0);
    observeWorkerRemoteTick(state, tick({ pending: OWED_PENDING, received: 1 }), 0);
    expect(arms).toEqual(["pull"]);

    observeWorkerRemoteTick(state, tick({ connected: true, pullSnapshots: 1 }), 0);
    expect(disarms).toEqual(["pull"]);
  });

  test("an idle connected client is never armed for being quiet", () => {
    const arms: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble({ arms, disarms: [] });
    state.remotePullWork = new LaneWork(() => state.recovery, "pull");

    observeWorkerRemoteTick(state, tick({ connected: true, pullAttempted: 0 }), 0);

    expect(state.remotePending).toEqual(EMPTY_PENDING);
    expect(arms).toEqual([]);
  });

  // The arm gates on the scope lane alone, never on pending being non-empty. A durable replay
  // blocked while online owns `pending.mutations` and waits on transport ingress rather than on the
  // loop, so arming for it declares a healthy client wedged once the idle deadline passes.
  test("a blocked replay's own pending never arms the pull lane", () => {
    const arms: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble({ arms, disarms: [] });
    state.remotePullWork = new LaneWork(() => state.recovery, "pull");

    observeWorkerRemoteTick(
      state,
      tick({ pending: { ...EMPTY_PENDING, mutations: 1 }, received: 1 }),
      0,
    );
    expect(arms).toEqual([]);

    observeWorkerRemoteTick(
      state,
      tick({ pending: { ...EMPTY_PENDING, inflight: 1 }, received: 1 }),
      0,
    );
    expect(arms).toEqual([]);
  });

  // The other exclusion, and the converse input: scope work the actor genuinely owes but has parked
  // behind a permanent diagnostic it will not re-attempt until the live manifest changes. Only the
  // diagnostic differs across these two ticks, so the arm follows it and not the pending.
  test("a parked pull diagnostic suppresses the arm for scope the actor still owes", () => {
    const arms: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble({ arms, disarms: [] });
    state.remotePullWork = new LaneWork(() => state.recovery, "pull");

    observeWorkerRemoteTick(
      state,
      tick({ pending: OWED_PENDING, pullDiagnostics: 1, pullError: "apply failed" }),
      0,
    );
    expect(state.remotePending).toEqual(OWED_PENDING);
    expect(arms).toEqual([]);

    observeWorkerRemoteTick(state, tick({ pending: OWED_PENDING, pullSnapshots: 1 }), 0);
    expect(arms).toEqual(["pull"]);
  });

  test("a tick with ingress signals pull-lane progress and a tick without does not", () => {
    const progress: (string | undefined)[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble({ arms: [], disarms: [], progress });

    observeWorkerRemoteTick(state, tick({ pullAttempted: 0, received: 1 }), 0);
    expect(progress).toEqual(["pull"]);

    observeWorkerRemoteTick(state, tick({ pullAttempted: 1, sent: 4, storeJobs: 3 }), 0);
    expect(progress).toEqual(["pull"]);
  });

  test("a permanent pull diagnostic holds the error status until a snapshot applies", () => {
    const state = workerState({});

    observeWorkerRemoteTick(
      state,
      tick({ connected: true, pullDiagnostics: 1, pullError: "apply failed" }),
      0,
    );
    expect(state.remoteEvent).toMatchObject({ error: "apply failed", status: "error" });

    observeWorkerRemoteTick(state, tick({ connected: true, pullAttempted: 0 }), 0);
    expect(state.remoteEvent).toMatchObject({ status: "error" });

    observeWorkerRemoteTick(state, tick({ connected: true, pullSnapshots: 1 }), 0);
    expect(state.remoteEvent).toMatchObject({ status: "idle" });
  });

  test("publishes the settlement vectors paired with the event that reports them", () => {
    const published: (readonly unknown[])[] = [];
    const state = workerState({});
    state.emitRemote = (_event, settlements) => void published.push(settlements);

    observeWorkerRemoteTick(
      state,
      tick({
        settlements: [
          {
            functionName: "documents:write",
            mutationId: "m1",
            outcome: "applied",
            retainedRevisions: [],
          },
        ],
      }),
      0,
    );

    expect(published).toEqual([[expect.objectContaining({ mutationId: "m1" })]]);
  });
});

describe("the browser loop over the shared remote schedule", () => {
  test("a failed actor turn always clears the recovery in-flight fence", async () => {
    const lifecycle: string[] = [];
    const state = workerState({
      pull: async () => Promise.reject(new Error("network turn failed")),
    });
    state.recovery = {
      arm: () => () => undefined,
      get remoteGeneration() {
        return 0;
      },
      onRemoteActive: () => lifecycle.push("active"),
      onRemoteIdle: () => lifecycle.push("idle"),
      onRemoteSettled: () => lifecycle.push("settled"),
      progress: () => undefined,
    } as unknown as StoreRecovery;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 10));
    stop();

    expect(lifecycle).toEqual(["active", "settled"]);
  });

  test("offline then online cannot idle until a fresh generation connects", async () => {
    const events: EmbeddedEvent[] = [];
    let closes = 0;
    let releaseFirstPull!: () => void;
    let pulls = 0;
    const firstPull = new Promise<void>((resolve) => {
      releaseFirstPull = resolve;
    });
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteEventGeneration: 7,
      remoteNetworkOnline: true,
      pull: async () => {
        pulls += 1;
        if (pulls === 1) await firstPull;
        return tick({ pullAttempted: 0 });
      },
    });
    state.remoteTransport = { close: async () => void (closes += 1) } as never;

    const stop = startWorkerRemoteLoop(
      state,
      () => undefined,
      () => undefined,
      7,
    );
    await Promise.resolve();
    writeWorkerRemoteNetwork(state, false);
    writeWorkerRemoteNetwork(state, true);
    releaseFirstPull();
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(closes).toBe(1);
    expect(state.remoteSocket).toEqual({ kind: "invalidated", refusedSocket: false });
    expect(events).toContainEqual(expect.objectContaining({ status: "offline" }));
    expect(events).toContainEqual(expect.objectContaining({ status: "starting" }));
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle" }));

    writeWorkerRemoteConnection(state, true, 6);
    state.remoteWake?.(true);
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(state.remoteSocket).toEqual({ kind: "invalidated", refusedSocket: false });
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle" }));

    writeWorkerRemoteConnection(state, true, 7);
    state.remoteWake?.(true);
    await new Promise((resolve) => setTimeout(resolve, 20));
    stop();

    expect(events).toContainEqual(expect.objectContaining({ status: "connected" }));
    expect(events).toContainEqual(expect.objectContaining({ status: "idle" }));
  });

  test("an online hint clears a failed pull backoff immediately", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      connected: false,
      pull: async () => {
        pulls += 1;
        if (pulls === 1) throw new Error("network unavailable");
        return tick({ pullAttempted: 0 });
      },
    });

    const stop = startWorkerRemoteLoop(state);
    const failedDeadline = getTimerTime() + 1_000;
    while (
      !events.some(
        (event) =>
          event.type === "remote" &&
          event.status === "starting" &&
          event.error === "network unavailable",
      )
    ) {
      if (getTimerTime() >= failedDeadline) throw new Error("first pull did not fail");
      await new Promise((resolve) => setTimeout(resolve, 5));
    }

    writeWorkerRemoteNetwork(state, true);
    const reconnectDeadline = getTimerTime() + 250;
    while (pulls < 2 && getTimerTime() < reconnectDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pulls).toBe(2);
  });

  test("never reports idle while the transport is disconnected", async () => {
    const events: EmbeddedEvent[] = [];
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      connected: false,
      pull: async () => tick({ pullAttempted: 0 }),
    });

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    stop();

    expect(events).toContainEqual(expect.objectContaining({ status: "starting", type: "remote" }));
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("the remote scheduler makes no attempts while offline and resumes on the online wake", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteNetworkOnline: false,
      pull: async () => {
        pulls += 1;
        return tick({ pullAttempted: 0 });
      },
    });

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    state.remoteWake?.(true);
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(pulls).toBe(0);
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));

    writeWorkerRemoteNetwork(state, true);
    const resumedDeadline = getTimerTime() + 250;
    while (pulls === 0 && getTimerTime() < resumedDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pulls).toBe(1);
  });

  test("a turn that fails after an offline hint stays dormant and publicly offline", async () => {
    const events: EmbeddedEvent[] = [];
    let rejectPull: ((error: Error) => void) | undefined;
    let pulls = 0;
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteNetworkOnline: true,
      pull: async () => {
        pulls += 1;
        if (pulls > 1) return tick({ pullAttempted: 0 });
        return await new Promise<RemoteTick>((_resolve, reject) => {
          rejectPull = reject;
        });
      },
    });

    const stop = startWorkerRemoteLoop(state);
    while (pulls === 0) await new Promise((resolve) => setTimeout(resolve, 0));
    writeWorkerRemoteNetwork(state, false);
    const offlineEventIndex = events.length - 1;
    rejectPull?.(new Error("network unavailable"));
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(pulls).toBe(1);
    expect(events.at(-1)).toMatchObject({
      error: "network unavailable",
      status: "offline",
      type: "remote",
    });
    expect(
      events
        .slice(offlineEventIndex)
        .some((event) => event.type === "remote" && event.status === "starting"),
    ).toBe(false);

    writeWorkerRemoteNetwork(state, true);
    const resumedDeadline = getTimerTime() + 250;
    while (pulls < 2 && getTimerTime() < resumedDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pulls).toBe(2);
  });

  test("sleeps while idle and wakes when the authorized query scope changes", async () => {
    let pulls = 0;
    const remote = {
      pull: async () => {
        pulls += 1;
        return tick({ pullAttempted: 0 });
      },
      scope: { write: async (_scope: { subscriptions: unknown[] }) => undefined },
    };
    const state = workerState({});
    state.store = { remote } as never;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    const idlePulls = pulls;
    await new Promise((resolve) => setTimeout(resolve, 550));
    expect(pulls).toBe(idlePulls);

    await remote.scope.write({ subscriptions: [] });
    const deadline = getTimerTime() + 1_000;
    while (pulls === idlePulls && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pulls).toBe(idlePulls + 1);
  });

  test("a runner remote wake emission drives another actor turn", async () => {
    let pulls = 0;
    let emitRemoteWake: (() => void) | undefined;
    const state = workerState({
      pull: async () => {
        pulls += 1;
        return tick({ pullAttempted: 0 });
      },
    });
    state.runner = {
      invalidate: () => undefined,
      remote: {
        wake: {
          subscribe: (listener: () => void) => {
            emitRemoteWake = listener;
            return () => (emitRemoteWake = undefined);
          },
        },
      },
      rerunResults: () => undefined,
      subscribeEvents: () => () => undefined,
    } as unknown as Runner;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(pulls).toBe(1);
    expect(emitRemoteWake).toBeDefined();

    await new Promise((resolve) => setTimeout(resolve, 550));
    expect(pulls).toBe(1);

    emitRemoteWake?.();
    const deadline = getTimerTime() + 1_000;
    while (pulls === 1 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pulls).toBe(2);
  });

  test("a local commit withdraws the idle claim until the actor answers", async () => {
    const events: EmbeddedEvent[] = [];
    const listeners: ((event: unknown) => void)[] = [];
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      pull: async () => tick({ connected: true, pullAttempted: 0 }),
    });
    state.runner = {
      invalidate: () => undefined,
      rerunResults: () => undefined,
      subscribeEvents: (listener: (event: unknown) => void) => {
        listeners.push(listener);
        return () => undefined;
      },
    } as unknown as Runner;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(events).toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));

    for (const listener of listeners) {
      listener({
        changedTables: ["documents"],
        deletes: [],
        docWrites: [],
        source: "local",
        type: "data",
      });
    }

    expect(state.remotePending).toBeUndefined();
    expect(events.at(-1)).toMatchObject({ status: "tick", type: "remote" });
    stop();
  });

  // The turn in flight when the commit lands carries a `pending` snapshot that predates it, and the
  // worker installs that snapshot over the withdrawn one — so after the turn returns nothing in the
  // state says work is owed. The commit survives only because the wake it raised mid-turn is
  // remembered and re-run, which is what the second pull here is.
  test("a local commit landing mid-pull is not cancelled by that pull's drained snapshot", async () => {
    const listeners: ((event: unknown) => void)[] = [];
    let releasePull!: () => void;
    let pulls = 0;
    const inFlight = new Promise<void>((resolve) => {
      releasePull = resolve;
    });
    const state = workerState({
      pull: async () => {
        pulls += 1;
        if (pulls === 1) await inFlight;
        return tick({ connected: true, pullAttempted: 0 });
      },
    });
    state.runner = {
      invalidate: () => undefined,
      rerunResults: () => undefined,
      subscribeEvents: (listener: (event: unknown) => void) => {
        listeners.push(listener);
        return () => undefined;
      },
    } as unknown as Runner;

    const stop = startWorkerRemoteLoop(state);
    while (pulls === 0) await new Promise((resolve) => setTimeout(resolve, 0));
    for (const listener of listeners) {
      listener({
        changedTables: ["documents"],
        deletes: [],
        docWrites: [],
        source: "local",
        type: "data",
      });
    }
    expect(state.remotePending).toBeUndefined();

    releasePull();
    const deadline = getTimerTime() + 1_000;
    while (pulls < 2 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(state.remotePending).toEqual(EMPTY_PENDING);
    expect(pulls).toBe(2);
  });

  test("rotates a retired client instead of backing off forever", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    let retirements = 0;
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      pull: async () => {
        pulls += 1;
        throw new Error(
          "remote client retired: embedded:push failed: Embedded remote client has been permanently retired.",
        );
      },
    });

    const stop = startWorkerRemoteLoop(state, undefined, () => {
      retirements += 1;
    });
    await new Promise((resolve) => setTimeout(resolve, 40));
    stop();

    expect(pulls).toBe(1);
    expect(retirements).toBe(1);
    expect(state.remoteWake).toBeUndefined();
    expect(events).toContainEqual(
      expect.objectContaining({
        error: expect.stringContaining("retired"),
        status: "error",
        type: "remote",
      }),
    );
  });

  test("rotation mints a fresh author and restarts the actor under it", async () => {
    const starts: string[] = [];
    const runs: string[] = [];
    let activeClient = "";
    const remoteApi = {
      close: async () => undefined,
      identity: async () => undefined,
      pull: async () => tick({ pullAttempted: 0 }),
      scope: { write: async () => undefined },
      start: async (options: { clientId: string }) => {
        activeClient = options.clientId;
        starts.push(options.clientId);
      },
    };
    const state = workerState({});
    state.runner = {
      invalidate: () => undefined,
      remote: { scope: { write: async () => undefined } },
      rerunResults: () => undefined,
      subscribeEvents: () => () => undefined,
    } as unknown as Runner;
    state.store = {
      remote: remoteApi,
      remoteIngress: createRecordingIngress(),
      remoteRun: async () => void runs.push(activeClient),
    } as never;
    const remote = {
      authFetchToken: false,
      clientId: "client_retired",
      moduleGraphHash: "modules",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "wss://example.test",
    };

    await rotateRetiredClient(state, remote, false, () => undefined);
    const deadline = getTimerTime() + 1_000;
    while (runs.length < 1 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    state.remoteStop?.();

    expect(remote.clientId).not.toBe("client_retired");
    expect(starts).toEqual([remote.clientId]);
    expect(runs).toEqual([remote.clientId]);
  });

  test("stops rotating after the breaker trips and surfaces the terminal retirement signal", async () => {
    const events: EmbeddedEvent[] = [];
    const starts: string[] = [];
    const remoteApi = {
      close: async () => undefined,
      identity: async () => undefined,
      pull: async () => tick({ pullAttempted: 0 }),
      scope: { write: async () => undefined },
      start: async (options: { clientId: string }) => {
        starts.push(options.clientId);
      },
    };
    const state = workerState({ emit: (event: EmbeddedEvent) => events.push(event) });
    state.runner = {
      invalidate: () => undefined,
      remote: { scope: { write: async () => undefined } },
      rerunResults: () => undefined,
      subscribeEvents: () => () => undefined,
    } as unknown as Runner;
    state.store = {
      remote: remoteApi,
      remoteIngress: createRecordingIngress(),
      remoteRun: async () => undefined,
    } as never;
    const remote = {
      authFetchToken: false,
      clientId: "client_0",
      moduleGraphHash: "modules",
      contractId: "sha256:test-contract",
      schemaHash: "schema",
      url: "wss://example.test",
    };

    for (let attempt = 0; attempt < 4; attempt += 1) {
      await rotateRetiredClient(state, remote, false, () => undefined);
    }
    state.remoteStop?.();

    expect(starts).toHaveLength(3);
    expect(state.remoteStop).toBeUndefined();
    expect(events).toContainEqual(
      expect.objectContaining({ degradation: "retired", type: "runtime" }),
    );
  });

  test("stops pulling after a deployment mismatch while leaving the local runtime open", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    let eventSubscriptionStopped = false;
    const state = workerState({
      emit: (event: EmbeddedEvent) => events.push(event),
      pull: async () => {
        pulls += 1;
        throw new Error(
          "remote deployment mismatch: embedded:pull failed: Embedded protocol 5 is not supported.",
        );
      },
    });
    state.runner = {
      invalidate: () => undefined,
      rerunResults: () => undefined,
      subscribeEvents: () => () => {
        eventSubscriptionStopped = true;
      },
    } as unknown as Runner;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(pulls).toBe(1);
    expect(eventSubscriptionStopped).toBe(true);
    expect(state.remoteWake).toBeUndefined();
    expect(events).toContainEqual(
      expect.objectContaining({
        degradation: "deployment-mismatch",
        type: "runtime",
      }),
    );
    expect(events).toContainEqual(
      expect.objectContaining({
        nextRunAt: undefined,
        status: "error",
        type: "remote",
      }),
    );

    stop();
  });
});

/**
 * `navigator.onLine` reading false does not stop the transport from connecting — the socket lives
 * in a worker the page's offline signal never reaches. So a socket can open mid-window, and the
 * only thing that can adopt one is a fresh `onopen`.
 */
test("a socket that opened during an offline hint is replaced once the hint clears", () => {
  let closes = 0;
  const state = workerState({ remoteNetworkOnline: true });
  state.remoteTransport = {
    close: () => {
      closes += 1;
      return Promise.resolve();
    },
  } as unknown as WorkerState["remoteTransport"];
  state.remoteWake = () => undefined;

  writeWorkerRemoteNetwork(state, false);
  const duringWindow = closes;
  writeWorkerRemoteConnection(state, true, state.remoteEventGeneration ?? 0);
  writeWorkerRemoteNetwork(state, true);

  expect(closes).toBeGreaterThan(duringWindow);
});

const RESTART_REMOTE = {
  authFetchToken: false,
  clientId: "client",
  contractId: "sha256:test-contract",
  moduleGraphHash: "modules",
  schemaHash: "schema",
  url: "https://example.convex.cloud",
};

/** A worker state the real start path can run against, so each incarnation opens its own transport. */
function restartableState(ingress: RecordingIngress): WorkerState {
  return {
    emit: () => undefined,
    runner: {
      handleUpload: async () => ({ storageId: "" }),
      invalidate: () => undefined,
      rerunResults: () => undefined,
      subscribeEvents: () => () => undefined,
    },
    store: {
      remoteIngress: ingress,
      remoteRun: async () => new Promise<void>(() => undefined),
      remote: {
        close: async () => undefined,
        identity: async () => undefined,
        pull: async () => tick({ pullAttempted: 0 }),
        scope: { write: async () => undefined },
        start: async () => undefined,
      },
    },
  } as unknown as WorkerState;
}

test("a stopped connection cannot break the socket the next incarnation opens", async () => {
  const ingress = createRecordingIngress();
  const state = restartableState(ingress);
  const closes = () => ingress.signals.filter((signal) => signal.kind === "closed").length;

  await ensureWorkerRemoteStarted(state, RESTART_REMOTE, false, () => undefined);
  writeWorkerRemoteNetwork(state, false);
  writeWorkerRemoteConnection(state, true, state.remoteEventGeneration ?? 0);
  await stopWorkerRemote(state);
  await ensureWorkerRemoteStarted(state, RESTART_REMOTE, false, () => undefined);
  const opened = closes();

  writeWorkerRemoteNetwork(state, true);

  expect(closes()).toBe(opened);
  await stopWorkerRemote(state);
});
