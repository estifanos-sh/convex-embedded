import { describe, expect, test } from "vitest";

import type { DiagnosticEvent as EmbeddedEvent } from "../../src/runtime/events";
import {
  assembleTransitionChunk,
  createRemoteTransport,
  rotateRetiredClient,
  startWorkerRemoteLoop,
  writeWorkerRemoteConnection,
  writeWorkerRemoteNetwork,
  type WorkerState,
  type RemoteTransportLimits,
} from "../../src/browser/runtime";
import { mergeRemoteTicks, remotePendingIsEmpty, remoteTickHasWork } from "../../src/runtime/rev";
import type { RemoteTick } from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";
import { withScriptedSocketServer } from "../testkit/socket";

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

const chunkFrame = (
  chunk: string,
  partNumber: number,
  totalParts: number,
  transitionId: string,
): string =>
  JSON.stringify({ chunk, partNumber, totalParts, transitionId, type: "TransitionChunk" });

function transportLimits(overrides: Partial<RemoteTransportLimits> = {}): RemoteTransportLimits {
  return {
    inboxBytes: 1_024,
    inboxCount: 8,
    messageBytes: 1_024,
    totalParts: 8,
    ...overrides,
  };
}

/**
 * A transport plus a signal for the moment it gives up on its connection.
 *
 * Over a real socket the server's frames arrive on separate turns, so a burst overflows the inbox
 * only if nothing reads between arrivals. `disconnected` is the transport's own
 * `onConnectionChange` edge, which is the one deterministic point at which the burst has landed;
 * polling `receive` instead consumes the burst it is supposed to overflow.
 */
function createTestTransport(limits: RemoteTransportLimits) {
  let announce: (() => void) | undefined;
  const disconnected = new Promise<void>((resolve) => {
    announce = resolve;
  });
  const transport = createRemoteTransport(
    30_000,
    () => undefined,
    () => undefined,
    async () => ({ storageId: "" }),
    () => undefined,
    () => undefined,
    (connected) => {
      if (!connected) announce?.();
    },
    limits,
  );
  return Object.assign(transport, { disconnected });
}

describe("transition chunk reassembly", () => {
  test("passes a whole server message straight through", () => {
    const raw = '{"type":"Transition","modifications":[]}';
    const step = assembleTransitionChunk(undefined, raw);
    expect(step.message).toBe(raw);
    expect(step.buffer).toBeUndefined();
  });

  test("joins ordered chunks into the full transition the actor expects", () => {
    const full = '{"type":"Transition","modifications":[{"queryId":1}]}';
    const parts = [full.slice(0, 15), full.slice(15, 34), full.slice(34)];
    const step0 = assembleTransitionChunk(undefined, chunkFrame(parts[0], 0, 3, "t1"));
    expect(step0.message).toBeUndefined();
    const step1 = assembleTransitionChunk(step0.buffer, chunkFrame(parts[1], 1, 3, "t1"));
    expect(step1.message).toBeUndefined();
    const step2 = assembleTransitionChunk(step1.buffer, chunkFrame(parts[2], 2, 3, "t1"));
    expect(step2.message).toBe(full);
    expect(step2.buffer).toBeUndefined();
  });

  test("rejects a chunk that arrives out of order", () => {
    const step0 = assembleTransitionChunk(undefined, chunkFrame("a", 0, 2, "t1"));
    expect(() => assembleTransitionChunk(step0.buffer, chunkFrame("c", 2, 2, "t1"))).toThrow();
  });

  test("clears an incomplete chunk sequence when a whole message arrives", () => {
    const step0 = assembleTransitionChunk(undefined, chunkFrame("a", 0, 2, "t1"));
    const raw = '{"type":"Ping","note":"TransitionChunk"}';
    const step1 = assembleTransitionChunk(step0.buffer, raw);
    expect(step1).toEqual({ buffer: undefined, message: raw });
  });

  test("rejects chunks that do not assemble to a Transition", () => {
    expect(() =>
      assembleTransitionChunk(undefined, chunkFrame('{"type":"Ping"}', 0, 1, "t1")),
    ).toThrow(/expected Transition/);
  });

  test("rejects excessive chunk counts before retaining parts", () => {
    const limits = transportLimits({ messageBytes: 1_024, totalParts: 2 });
    expect(() => assembleTransitionChunk(undefined, chunkFrame("a", 0, 3, "t1"), limits)).toThrow(
      /input limit/,
    );
  });

  test("rejects a chunk sequence whose assembled bytes exceed the message ceiling", () => {
    const limits = transportLimits({ messageBytes: 180, totalParts: 4 });
    const step0 = assembleTransitionChunk(
      undefined,
      chunkFrame("a".repeat(70), 0, 4, "t1"),
      limits,
    );
    const step1 = assembleTransitionChunk(
      step0.buffer,
      chunkFrame("b".repeat(70), 1, 4, "t1"),
      limits,
    );
    expect(() =>
      assembleTransitionChunk(step1.buffer, chunkFrame("c".repeat(70), 2, 4, "t1"), limits),
    ).toThrow(/input limit/);
  });
});

describe("remote transport over a real websocket", () => {
  test("closes on an inbox-byte burst before retaining the overflowing message", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(transportLimits({ inboxBytes: 80, inboxCount: 4 }));
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);
      const message = JSON.stringify({ payload: "x".repeat(45), type: "Ping" });

      connection.send(message);
      connection.send(message);

      await transport.disconnected;
      await expect(transport.receive({ timeoutMs: 0 })).resolves.toEqual({
        kind: "closed",
        reason: "websocket transport input limit exceeded",
      });
      expect(await connection.closed()).toEqual({ code: 4009, reason: "invalid server message" });
    });
  });

  test("closes on an inbox-count burst and reconnects with empty accounting", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(transportLimits({ inboxCount: 2 }));
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      connection.send('{"type":"Ping","n":1}');
      connection.send('{"type":"Ping","n":2}');
      connection.send('{"type":"Ping","n":3}');

      await transport.disconnected;
      await expect(transport.receive({ timeoutMs: 0 })).resolves.toEqual({
        kind: "closed",
        reason: "websocket transport input limit exceeded",
      });
      expect(await connection.closed()).toEqual({ code: 4009, reason: "invalid server message" });

      await transport.connect({ url: server.url });
      const replacement = await server.connection(1);
      const message = '{"type":"Ping","n":4}';
      replacement.send(message);
      await expect(transport.receive({ timeoutMs: 2_000 })).resolves.toEqual({
        kind: "message",
        message,
      });
      await transport.close();
    });
  });

  test("releases inbox bytes when messages are received", async () => {
    await withScriptedSocketServer(async (server) => {
      const limits = transportLimits({ inboxBytes: 80, inboxCount: 4 });
      const transport = createTestTransport(limits);
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);
      const message = JSON.stringify({ payload: "x".repeat(45), type: "Ping" });

      connection.send(message);
      await expect(transport.receive({ timeoutMs: 2_000 })).resolves.toEqual({
        kind: "message",
        message,
      });
      connection.send(message);
      await expect(transport.receive({ timeoutMs: 2_000 })).resolves.toEqual({
        kind: "message",
        message,
      });
      expect(connection.closes).toEqual([]);
      await transport.close();
    });
  });

  test("drops a partial chunk buffer after overflow before reconnecting", async () => {
    await withScriptedSocketServer(async (server) => {
      const limits = transportLimits({ messageBytes: 180, totalParts: 4 });
      const transport = createTestTransport(limits);
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      connection.send(chunkFrame("a".repeat(70), 0, 4, "old"));
      connection.send(chunkFrame("b".repeat(70), 1, 4, "old"));
      connection.send(chunkFrame("c".repeat(70), 2, 4, "old"));

      await transport.disconnected;
      await expect(transport.receive({ timeoutMs: 0 })).resolves.toEqual({
        kind: "closed",
        reason: "websocket transport input limit exceeded",
      });
      expect(await connection.closed()).toEqual({ code: 4009, reason: "invalid server message" });

      await transport.connect({ url: server.url });
      const replacement = await server.connection(1);
      const message = '{"type":"Transition","modifications":[]}';
      replacement.send(message);
      await expect(transport.receive({ timeoutMs: 2_000 })).resolves.toEqual({
        kind: "message",
        message,
      });
      await transport.close();
    });
  });

  // Every close the transport issues goes through `WebSocket.close`, which throws
  // `InvalidAccessError` for the reserved range. A fake that accepted any number certified 1009 as
  // correct three times over, so the code the transport actually chooses is asserted here against
  // the socket that enforces the rule.
  test("closes with a code and reason the real socket accepts", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(transportLimits({ inboxCount: 1 }));
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      connection.send('{"type":"Ping","n":1}');
      connection.send('{"type":"Ping","n":2}');
      await transport.disconnected;

      const close = await connection.closed();
      expect(close.code).toBeGreaterThanOrEqual(3_000);
      expect(close.code).toBeLessThanOrEqual(4_999);
      expect(new TextEncoder().encode(close.reason).byteLength).toBeLessThanOrEqual(123);
    });
  });

  test("puts what it sends on the wire", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(transportLimits());
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      await transport.send({ message: '{"type":"Connect"}' });

      expect(await connection.waitForReceived(1)).toEqual(['{"type":"Connect"}']);
      await transport.close();
    });
  });

  test("refuses to send once the connection is gone", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(transportLimits());
      await transport.connect({ url: server.url });
      const connection = await server.connection(0);

      connection.terminate(4_100, "deployment restarted");
      await expect(transport.receive({ timeoutMs: 2_000 })).resolves.toEqual({
        kind: "closed",
        reason: "deployment restarted",
      });

      await expect(transport.send({ message: '{"type":"Ping"}' })).rejects.toThrow(
        /websocket is not connected/,
      );
    });
  });

  // The fake never fired `onclose` at all, so a server-initiated drop and the reconnect after it
  // were both unreachable from this file.
  test("recovers a working connection after the server drops it", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(transportLimits());
      await transport.connect({ url: server.url });
      (await server.connection(0)).terminate(4_100, "deployment restarted");
      await expect(transport.receive({ timeoutMs: 2_000 })).resolves.toEqual({
        kind: "closed",
        reason: "deployment restarted",
      });

      await transport.connect({ url: server.url });
      const replacement = await server.connection(1);
      await transport.send({ message: '{"type":"Connect"}' });
      expect(await replacement.waitForReceived(1)).toEqual(['{"type":"Connect"}']);

      replacement.send('{"type":"Transition","modifications":[]}');
      await expect(transport.receive({ timeoutMs: 2_000 })).resolves.toEqual({
        kind: "message",
        message: '{"type":"Transition","modifications":[]}',
      });
      await transport.close();
    });
  });

  test("reports a connect failure rather than hanging when nothing is listening", async () => {
    const server = await (async () => {
      let captured = "";
      await withScriptedSocketServer(async (running) => {
        captured = running.url;
      });
      return captured;
    })();

    const transport = createTestTransport(transportLimits());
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
      remoteConnected: true,
      remoteEventGeneration: 2,
      remoteEventSequence: 0,
    } as unknown as WorkerState;

    writeWorkerRemoteConnection(state, false, 1);
    expect(state.remoteConnected).toBe(true);
    expect(events).toEqual([]);

    writeWorkerRemoteConnection(state, false, 2);
    expect(state.remoteConnected).toBe(false);
    expect(events.at(-1)).toMatchObject({ generation: 2, sequence: 1, status: "offline" });
  });

  test("a failed actor turn always clears the recovery in-flight fence", async () => {
    const lifecycle: string[] = [];
    const state = {
      recovery: {
        arm: () => () => undefined,
        get remoteGeneration() {
          return 0;
        },
        onRemoteActive: () => lifecycle.push("active"),
        onRemoteIdle: () => lifecycle.push("idle"),
        onRemoteSettled: () => lifecycle.push("settled"),
        progress: () => undefined,
      },
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => Promise.reject(new Error("network turn failed")),
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 10));
    stop();

    expect(lifecycle).toEqual(["active", "settled"]);
  });

  test("network loss invalidates and breaks the active socket before reconnect wake", () => {
    const events: EmbeddedEvent[] = [];
    let closes = 0;
    const wakes: boolean[] = [];
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      remoteNetworkOnline: true,
      remoteTransport: { close: async () => void (closes += 1) },
      remoteWake: (immediate: boolean) => void wakes.push(immediate),
    } as unknown as WorkerState;

    writeWorkerRemoteNetwork(state, false);
    writeWorkerRemoteNetwork(state, true);

    expect(closes).toBe(1);
    expect(state.remoteConnected).toBe(false);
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
    expect(state.remoteReconnectRequired).toBe(true);
    expect(events.at(-1)).toMatchObject({ status: "starting", type: "remote" });
  });

  test("offline then online cannot idle until a fresh generation connects", async () => {
    const events: EmbeddedEvent[] = [];
    let closes = 0;
    let releaseFirstPull!: () => void;
    let pulls = 0;
    const firstPull = new Promise<void>((resolve) => {
      releaseFirstPull = resolve;
    });
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      remoteEventGeneration: 7,
      remoteEventSequence: 0,
      remoteNetworkOnline: true,
      remoteTransport: { close: async () => void (closes += 1) },
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            if (pulls === 1) await firstPull;
            return tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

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
    expect(state.remoteConnected).toBe(false);
    expect(events).toContainEqual(expect.objectContaining({ status: "offline" }));
    expect(events).toContainEqual(expect.objectContaining({ status: "starting" }));
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle" }));

    writeWorkerRemoteConnection(state, true, 6);
    state.remoteWake?.(true);
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(state.remoteConnected).toBe(false);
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
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: false,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            if (pulls === 1) throw new Error("network unavailable");
            return tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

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
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: false,
      runner: { subscribeEvents: () => () => undefined },
      store: { remote: { pull: async () => tick({ pullAttempted: 0 }) } },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    stop();

    expect(events).toContainEqual(expect.objectContaining({ status: "starting", type: "remote" }));
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("the remote scheduler makes no attempts while offline and resumes on the online wake", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      remoteNetworkOnline: false,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            return tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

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
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      remoteNetworkOnline: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            if (pulls > 1) return tick({ pullAttempted: 0 });
            return await new Promise<RemoteTick>((_resolve, reject) => {
              rejectPull = reject;
            });
          },
        },
      },
    } as unknown as WorkerState;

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
    expect(state.remoteConnected).toBe(false);
    expect(state.remoteReconnectRequired).toBe(true);
  });

  test("does not report synced after a permanent pull diagnostic", async () => {
    const events: EmbeddedEvent[] = [];
    let pull = 0;
    let wake: (() => void) | undefined;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: {
        remote: {
          wake: {
            subscribe: (listener: () => void) => {
              wake = listener;
              return () => undefined;
            },
          },
        },
        subscribeEvents: () => () => undefined,
      },
      store: {
        remote: {
          pull: async () => {
            pull += 1;
            if (pull === 1)
              return tick({ connected: true, pullDiagnostics: 1, pullError: "apply failed" });
            if (pull === 2) return tick({ pullAttempted: 0 });
            if (pull === 3) return tick({ pullSnapshots: 1 });
            return tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    const firstDeadline = getTimerTime() + 1_000;
    while (!events.some((event) => event.type === "remote" && event.status === "error")) {
      if (getTimerTime() >= firstDeadline) throw new Error("pull diagnostic was not surfaced");
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    wake?.();
    while (
      events.filter((event) => event.type === "remote" && event.status === "error").length < 2
    ) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    expect(events.at(-1)).toMatchObject({ status: "error", type: "remote" });

    await new Promise((resolve) => setTimeout(resolve, 0));
    wake?.();
    const snapshotDeadline = getTimerTime() + 1_000;
    while (!events.some((event) => event.type === "remote" && event.status === "tick")) {
      if (getTimerTime() >= snapshotDeadline) throw new Error("successful snapshot did not apply");
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();
  });

  test("serializes push before pull and reports idle only after the whole turn", async () => {
    const events: EmbeddedEvent[] = [];
    let finishPull: ((value: RemoteTick) => void) | undefined;
    let firstPull = true;
    let pushes = 0;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              return {
                state: "settled" as const,
                tick: tick({ pullAttempted: 0, pushAccepted: 1, pushAttempted: 1 }),
              };
            },
          },
          pull: async () => {
            if (!firstPull) return tick({ pullAttempted: 0 });
            firstPull = false;
            return await new Promise<RemoteTick>((resolve) => {
              finishPull = resolve;
            });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    const pushDeadline = getTimerTime() + 1_000;
    while (pushes < 1 && getTimerTime() < pushDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    expect(pushes).toBe(1);
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));

    finishPull?.(tick({ pullAttempted: 0 }));
    const idleDeadline = getTimerTime() + 1_000;
    while (!events.some((event) => event.type === "remote" && event.status === "idle")) {
      if (getTimerTime() >= idleDeadline) break;
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(events).toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("continues draining after transport ingress", () => {
    expect(remoteTickHasWork(tick({ received: 1 }))).toBe(true);
    expect(remoteTickHasWork(tick({ sent: 4, storeJobs: 6 }))).toBe(true);
  });

  test("keeps the latest explicit connectivity transition when ticks merge", () => {
    expect(mergeRemoteTicks(tick({ connected: true }), tick({ connected: false })).connected).toBe(
      false,
    );
    expect(mergeRemoteTicks(tick({ connected: false }), tick({})).connected).toBe(false);
  });

  test("keeps application and replication progress active", () => {
    expect(remoteTickHasWork(tick({ rowsApplied: 1 }))).toBe(true);
    expect(remoteTickHasWork(tick({ pushAccepted: 1 }))).toBe(true);
    expect(remoteTickHasWork(tick({ changedTables: ["documents"] }))).toBe(true);
  });

  test("waits for transport ingress after the actor owns a blocked backlog", async () => {
    const events: EmbeddedEvent[] = [];
    let pushes = 0;
    const blocked = {
      inflight: 1,
      mutations: 1,
      scope: 0,
      settlements: 0,
      uploads: 0,
    };
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              return {
                state: "blocked",
                tick: tick({
                  pending: blocked,
                  pullAttempted: 0,
                  pushAccepted: 1,
                  pushAttempted: 1,
                }),
              };
            },
          },
          pull: async () => tick({ pending: blocked, pullAttempted: 0 }),
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 30));
    stop();

    expect(pushes).toBe(1);
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("retains a blocked offline replay without polling non-progress ingress", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    let pushes = 0;
    const blocked = {
      inflight: 0,
      mutations: 1,
      scope: 0,
      settlements: 0,
      uploads: 0,
    };
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              return pushes === 1
                ? {
                    state: "blocked" as const,
                    tick: tick({ pending: blocked, pullAttempted: 0 }),
                  }
                : {
                    state: "settled" as const,
                    tick: tick({ pullAttempted: 0, pushAccepted: 1, pushAttempted: 1 }),
                  };
            },
          },
          pull: async () => {
            pulls += 1;
            return pulls === 1
              ? tick({ pending: blocked, pullAttempted: 0, received: 1 })
              : tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 30));

    expect(pushes).toBe(1);
    expect(pulls).toBe(1);
    expect(events).not.toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));

    state.remoteWake?.();
    const deadline = getTimerTime() + 1_000;
    while (pushes < 2 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pushes).toBe(2);
    expect(pulls).toBe(2);
    expect(events).toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("a turn returning with owed scope work continues at once instead of the keepalive", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    let wakes = 0;
    const owed = { inflight: 0, mutations: 0, scope: 1, settlements: 0, uploads: 0 };
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            return tick({ pending: owed, pullAttempted: 0, sent: 1 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    const wake = state.remoteWake;
    state.remoteWake = (immediate?: boolean) => {
      wakes += 1;
      wake?.(immediate);
    };
    await new Promise((resolve) => setTimeout(resolve, 30));
    stop();

    const turn = events.find((event) => event.type === "remote" && event.status === "tick");
    expect(turn).toBeDefined();
    expect(turn?.type === "remote" ? turn.nextRunAt : undefined).toBe(turn?.at);
    expect(pulls).toBeGreaterThan(1);
    expect(wakes).toBe(0);
  });

  test("owed scope work takes the pull-lane arm once, not once per turn", async () => {
    const arms: string[] = [];
    const owed = { inflight: 0, mutations: 0, scope: 1, settlements: 0, uploads: 0 };
    let pulls = 0;
    const state = {
      emit: () => undefined,
      recovery: {
        arm: (lane: string) => {
          arms.push(lane);
          return () => undefined;
        },
        get remoteGeneration() {
          return 0;
        },
        onRemoteActive: () => undefined,
        onRemoteIdle: () => undefined,
        onRemoteSettled: () => undefined,
        progress: () => undefined,
      },
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            return tick({ pending: owed, pullAttempted: 0, received: 1 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 30));
    stop();

    expect(pulls).toBeGreaterThan(2);
    expect(arms).toEqual(["pull"]);
  });

  test("a turn with ingress signals pull-lane progress and a turn without does not", async () => {
    const progress: (string | undefined)[] = [];
    const drained = { inflight: 0, mutations: 0, scope: 0, settlements: 0, uploads: 0 };
    let pulls = 0;
    const state = {
      emit: () => undefined,
      recovery: {
        arm: () => () => undefined,
        get remoteGeneration() {
          return 0;
        },
        onRemoteActive: () => undefined,
        onRemoteIdle: () => undefined,
        onRemoteSettled: () => undefined,
        progress: (_generation?: number, lane?: string) => progress.push(lane),
      },
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            return pulls === 1
              ? tick({ pending: drained, pullAttempted: 0, received: 1 })
              : tick({ pending: drained, pullAttempted: 1, sent: 4, storeJobs: 3 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    while (pulls < 1) await new Promise((resolve) => setTimeout(resolve, 1));
    expect(progress).toEqual(["pull"]);

    state.remoteWake?.();
    const deadline = getTimerTime() + 1_000;
    while (pulls < 2 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 1));
    }
    stop();

    expect(pulls).toBe(2);
    expect(progress).toEqual(["pull"]);
  });

  test("clears a retained blocked backlog after every pending lane drains", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    let pushes = 0;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              return {
                state: "blocked" as const,
                tick: tick({
                  pending: {
                    inflight: 1,
                    mutations: 1,
                    scope: 0,
                    settlements: 0,
                    uploads: 0,
                  },
                  pullAttempted: 0,
                  pushAttempted: 1,
                }),
              };
            },
          },
          pull: async () => {
            pulls += 1;
            return tick({ pullAttempted: 0, received: 1, rowsApplied: 1 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    const deadline = getTimerTime() + 1_000;
    while (!events.some((event) => event.type === "remote" && event.status === "idle")) {
      if (getTimerTime() >= deadline) break;
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pushes).toBe(1);
    expect(pulls).toBe(1);
    expect(events).toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("does not clear a concrete local push token with an older drained snapshot", async () => {
    const events: EmbeddedEvent[] = [];
    let listener: ((event: EmbeddedEvent) => void) | undefined;
    let finishFirstPull: ((tick: RemoteTick) => void) | undefined;
    let pulls = 0;
    let pushes = 0;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: {
        subscribeEvents: (next: (event: EmbeddedEvent) => void) => {
          listener = next;
          return () => undefined;
        },
      },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              return {
                state: pushes === 1 ? ("blocked" as const) : ("settled" as const),
                tick: tick({ pullAttempted: 0 }),
              };
            },
          },
          pull: async () => {
            pulls += 1;
            if (pulls > 1) return tick({ pullAttempted: 0 });
            return await new Promise<RemoteTick>((resolve) => {
              finishFirstPull = resolve;
            });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    const firstPullDeadline = getTimerTime() + 1_000;
    while (!finishFirstPull && getTimerTime() < firstPullDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    listener?.({
      at: 0,
      changedTables: ["documents"],
      commitSeq: 2,
      deletes: [],
      source: "local",
      type: "data",
      docWrites: [{ id: "row", row: {}, table: "documents" }],
    });
    finishFirstPull?.(tick({ pullAttempted: 0 }));
    const retryDeadline = getTimerTime() + 1_000;
    while (pushes < 2 && getTimerTime() < retryDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pushes).toBe(2);
    expect(pulls).toBe(2);
    expect(events).toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("gives a local mutation directly to the foreground push owner", async () => {
    let listener: ((event: EmbeddedEvent) => void) | undefined;
    let pulls = 0;
    let pushes = 0;
    const turns: string[] = [];
    const state = {
      remoteConnected: true,
      runner: {
        subscribeEvents: (next: (event: EmbeddedEvent) => void) => {
          listener = next;
          return () => undefined;
        },
      },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              turns.push("push");
              return {
                state: "settled" as const,
                tick: tick({ pullAttempted: 0, pushAccepted: 1, pushAttempted: 1 }),
              };
            },
          },
          pull: async () => {
            pulls += 1;
            turns.push("pull");
            return tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    const pullsBeforeMutation = pulls;
    const turnsBeforeMutation = turns.length;
    listener?.({
      at: 0,
      changedTables: ["documents"],
      commitSeq: 1,
      deletes: [],
      source: "local",
      type: "data",
      docWrites: [{ id: "document", row: {}, table: "documents" }],
    });
    const deadline = getTimerTime() + 1_000;
    while ((pushes < 2 || pulls <= pullsBeforeMutation) && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pushes).toBe(2);
    expect(pulls).toBe(pullsBeforeMutation + 1);
    expect(turns.slice(turnsBeforeMutation)).toEqual(["push", "pull"]);
  });

  test("replays a durable mutation envelope without row changes", async () => {
    let wakeRemote: (() => void) | undefined;
    let pushes = 0;
    const state = {
      remoteConnected: true,
      runner: {
        remote: {
          wake: {
            subscribe: (listener: () => void) => {
              wakeRemote = listener;
              return () => undefined;
            },
          },
        },
        subscribeEvents: () => () => undefined,
      },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              return {
                state: "settled" as const,
                tick: tick({ pullAttempted: 0, pushAccepted: 1, pushAttempted: 1 }),
              };
            },
          },
          pull: async () => tick({ pullAttempted: 0 }),
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    const pushesBeforeWake = pushes;
    wakeRemote?.();
    const deadline = getTimerTime() + 1_000;
    while (pushes === pushesBeforeWake && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pushes).toBe(pushesBeforeWake + 1);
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
    const state = {
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: { remote },
    } as unknown as WorkerState;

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

  test("keeps polling while a sent response is outstanding and sleeps once it arrives", async () => {
    let pulls = 0;
    let responded = false;
    const state = {
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            return responded
              ? tick({ pullAttempted: 0, received: 1 })
              : tick({
                  pending: {
                    inflight: 0,
                    mutations: 0,
                    scope: 1,
                    settlements: 0,
                    uploads: 0,
                  },
                  pullAttempted: 0,
                  sent: 1,
                });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    const awaitingDeadline = getTimerTime() + 2_000;
    while (pulls < 3 && getTimerTime() < awaitingDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    expect(pulls).toBeGreaterThanOrEqual(3);

    responded = true;
    await new Promise((resolve) => setTimeout(resolve, 700));
    const idlePulls = pulls;
    await new Promise((resolve) => setTimeout(resolve, 800));
    stop();

    expect(pulls).toBe(idlePulls);
  });

  test("settles when subscription send and authoritative pull complete in one actor turn", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            return pulls === 1
              ? tick({ pullAttempted: 1, received: 1, sent: 1 })
              : tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 800));
    stop();

    expect(pulls).toBe(1);
    expect(events).toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("an empty pending snapshot clears an obsolete response keepalive", async () => {
    const events: EmbeddedEvent[] = [];
    let pulls = 0;
    const state = {
      emit: (event: EmbeddedEvent) => events.push(event),
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            return tick({ pullAttempted: 0, sent: 1 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 800));
    stop();

    expect(pulls).toBe(1);
    expect(events).toContainEqual(expect.objectContaining({ status: "idle", type: "remote" }));
  });

  test("does not turn drained websocket ingress into a pull poll", async () => {
    const pulls: Array<boolean | undefined> = [];
    const state = {
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async (localProgress?: boolean) => {
            pulls.push(localProgress);
            return tick({ pullAttempted: 0, received: 1 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(pulls).toEqual([true]);

    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(pulls).toEqual([true]);

    state.remoteWake?.();
    const deadline = getTimerTime() + 1_000;
    while (pulls.length < 2 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pulls).toEqual([true, false]);
  });

  test("keeps polling while a multi-page remote scope stays outstanding", async () => {
    const pulls: Array<boolean | undefined> = [];
    let remaining = 2;
    const state = {
      remoteConnected: true,
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          pull: async (localProgress?: boolean) => {
            pulls.push(localProgress);
            if (remaining > 0) {
              remaining -= 1;
              return tick({
                pending: {
                  inflight: 0,
                  mutations: 0,
                  scope: 1,
                  settlements: 0,
                  uploads: 0,
                },
                pullAttempted: 0,
                received: 1,
                sent: 1,
              });
            }
            return tick({ pullAttempted: 0, received: 1, sent: 0 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    const deadline = getTimerTime() + 3_000;
    while (pulls.length < 3 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    const settled = pulls.length;
    await new Promise((resolve) => setTimeout(resolve, 800));
    stop();

    expect(settled).toBe(3);
    expect(pulls).toEqual([true, false, false]);
    expect(pulls.length).toBe(settled);
  });

  test("probes durable uploads only after local upload progress", async () => {
    let listener: ((event: EmbeddedEvent) => void) | undefined;
    const pulls: Array<boolean | undefined> = [];
    const state = {
      remoteConnected: true,
      runner: {
        subscribeEvents: (next: (event: EmbeddedEvent) => void) => {
          listener = next;
          return () => undefined;
        },
      },
      store: {
        remote: {
          pull: async (localProgress?: boolean) => {
            pulls.push(localProgress);
            return tick({ pullAttempted: 0 });
          },
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state);
    await new Promise((resolve) => setTimeout(resolve, 20));
    listener?.({
      at: 0,
      changedTables: ["_storage", "_pending_uploads", "_id_mappings"],
      deletes: [],
      source: "local",
      type: "data",
      docWrites: [],
    });
    const deadline = getTimerTime() + 1_000;
    while (pulls.length < 2 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    stop();

    expect(pulls).toEqual([true, true]);
  });

  test("rotates a retired client instead of backing off forever", async () => {
    const events: EmbeddedEvent[] = [];
    let pushes = 0;
    let retirements = 0;
    const state = {
      remoteConnected: true,
      emit: (event: EmbeddedEvent) => events.push(event),
      runner: { subscribeEvents: () => () => undefined },
      store: {
        remote: {
          doc: {
            push: async () => {
              pushes += 1;
              throw new Error(
                "remote client retired: embedded:push failed: Embedded remote client has been permanently retired.",
              );
            },
          },
          pull: async () => tick({ pullAttempted: 0 }),
        },
      },
    } as unknown as WorkerState;

    const stop = startWorkerRemoteLoop(state, undefined, () => {
      retirements += 1;
    });
    await new Promise((resolve) => setTimeout(resolve, 40));
    stop();

    expect(pushes).toBe(1);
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

  test("rotation mints a fresh author and re-pushes retained work after a complete restart", async () => {
    const starts: string[] = [];
    const pushAuthors: string[] = [];
    let activeClient = "";
    const remoteApi = {
      close: async () => undefined,
      doc: {
        push: async () => {
          pushAuthors.push(activeClient);
          return {
            state: "settled" as const,
            tick: tick({ pullAttempted: 0, pushAccepted: 1, pushAttempted: 1 }),
          };
        },
      },
      identity: async () => undefined,
      pull: async () => tick({ pullAttempted: 0 }),
      scope: { write: async () => undefined },
      start: async (options: { clientId: string }) => {
        activeClient = options.clientId;
        starts.push(options.clientId);
      },
    };
    const state = {
      remoteConnected: true,
      runner: {
        remote: { scope: { write: async () => undefined } },
        subscribeEvents: () => () => undefined,
      },
      store: { remote: remoteApi },
    } as unknown as WorkerState;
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
    while (pushAuthors.length < 1 && getTimerTime() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    state.remoteStop?.();

    expect(remote.clientId).not.toBe("client_retired");
    expect(starts).toEqual([remote.clientId]);
    expect(pushAuthors).toContain(remote.clientId);
  });

  test("stops rotating after the breaker trips and surfaces the terminal retirement signal", async () => {
    const events: EmbeddedEvent[] = [];
    const starts: string[] = [];
    const remoteApi = {
      close: async () => undefined,
      doc: {
        push: async () => ({
          state: "settled" as const,
          tick: tick({ pullAttempted: 0 }),
        }),
      },
      identity: async () => undefined,
      pull: async () => tick({ pullAttempted: 0 }),
      scope: { write: async () => undefined },
      start: async (options: { clientId: string }) => {
        starts.push(options.clientId);
      },
    };
    const state = {
      remoteConnected: true,
      emit: (event: EmbeddedEvent) => events.push(event),
      runner: {
        remote: { scope: { write: async () => undefined } },
        subscribeEvents: () => () => undefined,
      },
      store: { remote: remoteApi },
    } as unknown as WorkerState;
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
    const state = {
      remoteConnected: true,
      emit: (event: EmbeddedEvent) => events.push(event),
      runner: {
        subscribeEvents: () => () => {
          eventSubscriptionStopped = true;
        },
      },
      store: {
        remote: {
          pull: async () => {
            pulls += 1;
            throw new Error(
              "remote deployment mismatch: embedded:pull failed: Embedded protocol 5 is not supported.",
            );
          },
        },
      },
    } as unknown as WorkerState;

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
