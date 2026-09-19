import { describe, expect, test, vi } from "vitest";

import type { DiagnosticEvent as EmbeddedEvent } from "../../src/runtime/events";
import {
  createRemoteTransport,
  ensureWorkerRemoteStarted,
  observeWorkerRemoteTick,
  startWorkerRemoteLoop,
  stopWorkerRemote,
  writeWorkerRemoteConnection,
  writeWorkerRemoteNetwork,
  type WorkerState,
} from "../../src/browser/runtime";
import { LaneWork, type StoreRecovery } from "../../src/browser/recovery";
import { REMOTE_REPLICATE_ERROR_DELAY_MS, startRemoteLoop } from "../../src/runtime/replicate";
import type { Runner } from "../../src/runtime/runner";
import { consumeRemoteTick, remotePendingIsEmpty } from "../../src/runtime/rev";
import type {
  RemotePending,
  RemoteStartOptions,
  RemoteSurface,
  RemoteTick,
} from "../../src/storage/types";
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
      local: { configured: false },
      invalidate: () => undefined,
      rerun: () => undefined,
      events: { subscribe: () => () => undefined },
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
  storeChanges?: string[];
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
    onRemoteSettled: () => undefined,
    onStoreChange: () => record.storeChanges?.push("store-change"),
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

function pullRecovery() {
  const arms: string[] = [];
  const disarms: string[] = [];
  const state = workerState({});
  state.recovery = recoveryDouble({ arms, disarms });
  state.remotePullWork = new LaneWork(() => state.recovery, "pull");
  return { state, arms, disarms };
}

test("closing a connecting transport waits for open before closing its socket", async () => {
  const sockets: ConnectingSocket[] = [];
  class ConnectingSocket {
    static readonly CONNECTING = 0;
    static readonly OPEN = 1;
    readyState = ConnectingSocket.CONNECTING;
    onclose: ((event: CloseEvent) => void) | null = null;
    onerror: ((event: Event) => void) | null = null;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onopen: ((event: Event) => void) | null = null;
    readonly close = vi.fn();

    constructor(_url: string) {
      sockets.push(this);
    }
  }
  vi.stubGlobal("WebSocket", ConnectingSocket);
  try {
    const transport = createTestTransport(createRecordingIngress());
    const connection = transport.connect({ url: "ws://example.test" });
    const rejected = expect(connection).rejects.toThrow("websocket closed during connect");

    await transport.close();
    expect(sockets[0]?.close).not.toHaveBeenCalled();
    const socket = sockets[0]!;
    socket.readyState = ConnectingSocket.OPEN;
    socket.onopen?.({} as Event);

    expect(socket.close).toHaveBeenCalledOnce();
    await rejected;
  } finally {
    vi.unstubAllGlobals();
  }
});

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

  test("delivers an armed wake to the ingress", () => {
    vi.useFakeTimers();
    try {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);

      transport.armWake({ delayMs: 10 });
      vi.advanceTimersByTime(9);
      expect(ingress.signals).toEqual([]);
      vi.advanceTimersByTime(1);

      expect(ingress.signals).toEqual([{ kind: "wake" }]);
    } finally {
      vi.useRealTimers();
    }
  });

  test("supersedes a pending armed wake instead of accumulating callbacks", () => {
    vi.useFakeTimers();
    try {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);

      transport.armWake({ delayMs: 10 });
      transport.armWake({ delayMs: 20 });
      vi.advanceTimersByTime(10);
      expect(ingress.signals).toEqual([]);
      vi.advanceTimersByTime(10);

      expect(ingress.signals).toEqual([{ kind: "wake" }]);
    } finally {
      vi.useRealTimers();
    }
  });

  test("clears wake ownership before invoking ingress wake", () => {
    vi.useFakeTimers();
    try {
      let transport: ReturnType<typeof createRemoteTransport>;
      let wakes = 0;
      const baseIngress = createRecordingIngress();
      const ingress: RecordingIngress = {
        ...baseIngress,
        wake: () => {
          wakes += 1;
          if (wakes === 1) transport.armWake({ delayMs: 10 });
        },
      };
      transport = createTestTransport(ingress);

      transport.armWake({ delayMs: 10 });
      vi.advanceTimersByTime(10);
      expect(wakes).toBe(1);
      vi.advanceTimersByTime(10);

      expect(wakes).toBe(2);
    } finally {
      vi.useRealTimers();
    }
  });

  test("preserves a pending reconnect wake when the socket closes", async () => {
    vi.useFakeTimers();
    try {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);

      transport.armWake({ delayMs: 10 });
      await transport.close();
      vi.advanceTimersByTime(10);

      expect(ingress.signals).toEqual([
        { kind: "closed", reason: "client closed" },
        { kind: "wake" },
      ]);
    } finally {
      vi.useRealTimers();
    }
  });

  test("cancels an armed wake during terminal remote teardown", async () => {
    vi.useFakeTimers();
    try {
      const ingress = createRecordingIngress();
      const transport = createTestTransport(ingress);
      const state = workerState();
      state.remoteTransport = transport;
      (state.store.remote as unknown as { close: () => Promise<void> }).close = async () => {
        transport.armWake({ delayMs: 10 });
      };

      transport.armWake({ delayMs: 10 });
      await stopWorkerRemote(state);
      await stopWorkerRemote(state);
      vi.advanceTimersByTime(10);

      expect(ingress.signals).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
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
  test("terminal settlements signal fields without invalidating empty table sets", () => {
    const settled = vi.fn();
    const invalidate = vi.fn();
    const runner = {
      local: { configured: false },
      field: { settled },
      invalidate,
      rerun: vi.fn(),
    } as unknown as Runner;
    const emit = vi.fn();
    consumeRemoteTick(
      tick({
        settlements: [
          {
            functionName: "documents:bodyApply",
            mutationId: "mutation",
            outcome: "applied",
            retainedRevisions: [],
          },
        ],
      }),
      runner,
      emit,
    );
    expect(settled).toHaveBeenCalledWith(false);
    expect(invalidate).not.toHaveBeenCalled();

    consumeRemoteTick(tick({}), runner, emit);
    expect(settled).toHaveBeenCalledTimes(1);
  });

  test("rejected settlements request the stronger field refresh", () => {
    const settled = vi.fn();
    const runner = {
      local: { configured: false },
      field: { settled },
      invalidate: vi.fn(),
      rerun: vi.fn(),
    } as unknown as Runner;
    consumeRemoteTick(
      tick({
        settlements: [
          {
            functionName: "documents:bodyApply",
            mutationId: "mutation",
            outcome: "rejected",
            code: "EMBEDDED_REJECTED",
            retainedRevisions: [],
          },
        ],
      }),
      runner,
      () => undefined,
    );
    expect(settled).toHaveBeenCalledWith(true);
  });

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

  test("network-only ticks do not mark a store change", () => {
    const storeChanges: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble({ arms: [], disarms: [], storeChanges });

    observeWorkerRemoteTick(
      state,
      tick({ changedTables: ["documents"], received: 1, sent: 2, storeJobs: 3 }),
      0,
    );

    expect(storeChanges).toEqual([]);
  });

  test("an applied startup tick marks a store change despite error and pending work", () => {
    const storeChanges: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble({ arms: [], disarms: [], storeChanges });

    observeWorkerRemoteTick(
      state,
      tick({
        pullChangesApplied: 1,
        pullDiagnostics: 1,
        pullError: "apply failed",
        pending: OWED_PENDING,
        rowsApplied: 1,
      }),
      0,
    );

    expect(storeChanges).toEqual(["store-change"]);
    expect(state.remotePending).toEqual(OWED_PENDING);
    expect(state.remoteEvent).toMatchObject({ status: "error", type: "remote" });
  });

  test("NAPI store-change callbacks do not double-signal through the fallback", () => {
    const storeChanges: string[] = [];
    const state = workerState({});
    state.remoteStoreChangedSignal = true;
    state.recovery = recoveryDouble({ arms: [], disarms: [], storeChanges });

    observeWorkerRemoteTick(state, tick({ rowsApplied: 1 }), 0);

    expect(storeChanges).toEqual([]);
  });

  test("a superseded incarnation's tick reaches neither the projection nor the event stream", () => {
    const invalidated: string[][] = [];
    const state = workerState({ remoteEventGeneration: 3 });
    state.runner = {
      invalidate: (tables: string[]) => invalidated.push(tables),
      rerun: () => undefined,
      events: { subscribe: () => () => undefined },
    } as unknown as Runner;

    observeWorkerRemoteTick(state, tick({ changedTables: ["documents"] }), 2);

    expect(invalidated).toEqual([]);
    expect(state.remoteEvent).toBeUndefined();
  });

  test("holds the pull lane only while the actor's own pending owes scope work", () => {
    const { state, arms, disarms } = pullRecovery();

    observeWorkerRemoteTick(state, tick({ pending: OWED_PENDING, received: 1 }), 0);
    observeWorkerRemoteTick(state, tick({ pending: OWED_PENDING, received: 1 }), 0);
    expect(arms).toEqual(["pull"]);

    observeWorkerRemoteTick(state, tick({ connected: true, pullSnapshots: 1 }), 0);
    expect(disarms).toEqual(["pull"]);
  });

  test("an idle connected client is never armed for being quiet", () => {
    const { state, arms } = pullRecovery();

    observeWorkerRemoteTick(state, tick({ connected: true, pullAttempted: 0 }), 0);

    expect(state.remotePending).toEqual(EMPTY_PENDING);
    expect(arms).toEqual([]);
  });

  // The arm gates on the scope lane alone, never on pending being non-empty. A durable replay
  // blocked while online owns `pending.mutations` and waits on transport ingress rather than on the
  // loop, so arming for it declares a healthy client wedged once the idle deadline passes.
  test("a blocked replay's own pending never arms the pull lane", () => {
    const { state, arms } = pullRecovery();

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
    const { state, arms } = pullRecovery();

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

describe("the remote replication loop", () => {
  test("transport wakes stay remote-only while local events enter the upload lane", async () => {
    const pulls: boolean[] = [];
    const events: EmbeddedEvent[] = [];
    let emitRemoteWake: (() => void) | undefined;
    let emitEvent: ((event: unknown) => void) | undefined;
    const remote = {
      pull: async (localProgress: boolean) => {
        pulls.push(localProgress);
        return tick({ pullAttempted: 0 });
      },
      scope: { write: async () => undefined },
    } as unknown as RemoteSurface;
    const runner = {
      local: { configured: false },
      events: {
        subscribe: (listener: (event: unknown) => void) => {
          emitEvent = listener;
          return () => undefined;
        },
      },
      remote: {
        wake: {
          subscribe: (listener: () => void) => {
            emitRemoteWake = listener;
            return () => undefined;
          },
        },
      },
    } as unknown as Runner;
    const control = startRemoteLoop(
      remote,
      runner,
      async () => undefined,
      (event) => events.push(event as EmbeddedEvent),
    );
    try {
      while (pulls.length < 1) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true]);

      emitRemoteWake?.();
      while (pulls.length < 2) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true, false]);

      emitEvent?.({ source: "local", type: "data" });
      while (pulls.length < 3) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true, false, true]);
      const remoteEvents = events.filter(
        (event): event is Extract<EmbeddedEvent, { type: "remote" }> => event.type === "remote",
      );
      expect(
        remoteEvents.map(({ wakeCount, localProgressWakeCount }) => [
          wakeCount,
          localProgressWakeCount,
        ]),
      ).toEqual([
        [undefined, undefined],
        [undefined, undefined],
        [1, undefined],
        [1, 1],
      ]);
    } finally {
      control.stop();
    }
  });

  test("a resolved diagnostic turn retains local progress and later local events", async () => {
    vi.useFakeTimers();
    const pulls: boolean[] = [];
    let emitEvent: ((event: unknown) => void) | undefined;
    let releaseSecond!: () => void;
    const secondPull = new Promise<void>((resolve) => {
      releaseSecond = resolve;
    });
    const remote = {
      pull: async (localProgress: boolean) => {
        pulls.push(localProgress);
        if (pulls.length === 2) await secondPull;
        return pulls.length === 1
          ? tick({ pullDiagnostics: 1, pullError: "query hydration timed out" })
          : tick({ pullAttempted: 0, pullSnapshots: 1 });
      },
      scope: { write: async () => undefined },
    } as unknown as RemoteSurface;
    const runner = {
      local: { configured: false },
      events: {
        subscribe: (listener: (event: unknown) => void) => {
          emitEvent = listener;
          return () => undefined;
        },
      },
    } as unknown as Runner;
    const control = startRemoteLoop(
      remote,
      runner,
      async () => undefined,
      () => undefined,
    );
    try {
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toEqual([true]);

      await vi.advanceTimersByTimeAsync(REMOTE_REPLICATE_ERROR_DELAY_MS);
      expect(pulls).toEqual([true, true]);

      emitEvent?.({ source: "local", type: "data" });
      releaseSecond();
      await vi.advanceTimersByTimeAsync(0);
      vi.runAllTicks();
      expect(pulls).toEqual([true, true, true]);
    } finally {
      control.stop();
      vi.useRealTimers();
    }
  });

  test("a failed local-progress turn retains the upload claim for an immediate retry", async () => {
    const pulls: boolean[] = [];
    const remote = {
      pull: async (localProgress: boolean) => {
        pulls.push(localProgress);
        if (pulls.length === 1) throw new Error("offline");
        return tick({ pullAttempted: 0 });
      },
      scope: { write: async () => undefined },
    } as unknown as RemoteSurface;
    const control = startRemoteLoop(
      remote,
      {} as Runner,
      async () => undefined,
      () => undefined,
    );
    try {
      while (pulls.length < 1) await new Promise((resolve) => setTimeout(resolve, 0));
      control.wake(true);
      while (pulls.length < 2) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true, true]);
    } finally {
      control.stop();
    }
  });

  test("pull diagnostics retain backoff while new work wakes the loop", async () => {
    vi.useFakeTimers();
    let pulls = 0;
    const events: EmbeddedEvent[] = [];
    const remote = {
      pull: async () => {
        pulls += 1;
        return tick({
          pending: OWED_PENDING,
          pullDiagnostics: 1,
          pullError: "query hydration timed out",
        });
      },
      scope: { write: async () => undefined },
    } as unknown as RemoteSurface;
    const control = startRemoteLoop(
      remote,
      {} as Runner,
      async () => undefined,
      (event) => events.push(event),
    );
    try {
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toBe(1);
      expect(events.at(-1)).toMatchObject({
        error: "query hydration timed out",
        nextRunAt: REMOTE_REPLICATE_ERROR_DELAY_MS,
        status: "error",
      });

      for (let index = 0; index < 10; index += 1) control.wake();
      await vi.advanceTimersByTimeAsync(REMOTE_REPLICATE_ERROR_DELAY_MS - 1);
      expect(pulls).toBe(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(pulls).toBe(2);
    } finally {
      control.stop();
      vi.useRealTimers();
    }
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

    const stop = startWorkerRemoteLoop(state, () => undefined, 7);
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
      rerun: () => undefined,
      events: { subscribe: () => () => undefined },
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
      rerun: () => undefined,
      events: {
        subscribe: (listener: (event: unknown) => void) => {
          listeners.push(listener);
          return () => undefined;
        },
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
      rerun: () => undefined,
      events: {
        subscribe: (listener: (event: unknown) => void) => {
          listeners.push(listener);
          return () => undefined;
        },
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
      rerun: () => undefined,
      events: {
        subscribe: () => () => {
          eventSubscriptionStopped = true;
        },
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
  convexClientHeader: "convex-embedded-test",
  contractId: "sha256:test-contract",
  moduleGraphHash: "modules",
  schemaHash: "schema",
  url: "https://example.convex.cloud",
};

/** A worker state the real start path can run against, so each incarnation opens its own transport. */
function restartableState(
  ingress: RecordingIngress,
  starts: RemoteStartOptions[] = [],
): WorkerState {
  return {
    emit: () => undefined,
    runner: {
      local: { configured: false },
      upload: async () => ({ storageId: "" }),
      invalidate: () => undefined,
      rerun: () => undefined,
      events: { subscribe: () => () => undefined },
    },
    store: {
      remoteIngress: ingress,
      remoteRun: async () => new Promise<void>(() => undefined),
      remote: {
        close: async () => undefined,
        identity: async () => undefined,
        pull: async () => tick({ pullAttempted: 0 }),
        scope: { write: async () => undefined },
        start: async (options: RemoteStartOptions) => {
          starts.push(options);
        },
      },
    },
  } as unknown as WorkerState;
}

test("worker remote events preserve coalesced wake counters", async () => {
  const events: EmbeddedEvent[] = [];
  let pulls = 0;
  const state = workerState({
    emit: (event) => events.push(event),
    pull: async () => {
      pulls++;
      return tick({ connected: true });
    },
  });
  const stop = startWorkerRemoteLoop(state);
  try {
    while (pulls < 1) await new Promise((resolve) => setTimeout(resolve, 0));
    state.remoteWake?.();
    while (pulls < 2) await new Promise((resolve) => setTimeout(resolve, 0));
    const remoteEvents = events.filter(
      (event): event is Extract<EmbeddedEvent, { type: "remote" }> => event.type === "remote",
    );
    expect(remoteEvents.some((event) => event.wakeCount === 1)).toBe(true);
  } finally {
    stop();
  }
});

test("startup teardown cancels a wake armed during remote close", async () => {
  vi.useFakeTimers();
  try {
    const ingress = createRecordingIngress();
    const state = restartableState(ingress);
    const remote = state.store.remote as unknown as {
      close: () => Promise<void>;
      start: (options: RemoteStartOptions) => Promise<void>;
    };
    remote.start = async () => {
      throw new Error("startup failed");
    };
    remote.close = async () => {
      state.remoteTransport?.armWake({ delayMs: 10 });
    };

    await ensureWorkerRemoteStarted(state, RESTART_REMOTE, false, () => undefined);
    vi.advanceTimersByTime(10);
    expect(ingress.signals).toEqual([]);

    await stopWorkerRemote(state);
    vi.advanceTimersByTime(10);
    expect(ingress.signals).toEqual([]);
  } finally {
    vi.useRealTimers();
  }
});

test("a stopped connection cannot break the socket the next incarnation opens", async () => {
  const ingress = createRecordingIngress();
  const starts: RemoteStartOptions[] = [];
  const state = restartableState(ingress, starts);
  const closes = () => ingress.signals.filter((signal) => signal.kind === "closed").length;

  await ensureWorkerRemoteStarted(state, RESTART_REMOTE, false, () => undefined);
  expect(starts[0]).toMatchObject({ convexClientHeader: "convex-embedded-test" });
  expect(starts[0]).not.toHaveProperty("clientId");
  writeWorkerRemoteNetwork(state, false);
  writeWorkerRemoteConnection(state, true, state.remoteEventGeneration ?? 0);
  await stopWorkerRemote(state);
  await ensureWorkerRemoteStarted(state, RESTART_REMOTE, false, () => undefined);
  const opened = closes();

  writeWorkerRemoteNetwork(state, true);

  expect(closes()).toBe(opened);
  await stopWorkerRemote(state);
});
