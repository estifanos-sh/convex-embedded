import * as hegel from "@hegeldev/hegel";
import { EmbeddedError, IndeterminateMutationError } from "../../src/lib/error";
import * as gs from "@hegeldev/hegel/generators";
import { commitSpan, until, withRemote, workerPage } from "../testkit/runtime";
import { describe, expect, test, vi } from "vitest";

import { Change } from "../../src/runtime/change";
import type { WorkerRemote } from "../../src/browser/remote";
import type { Worker } from "../../src/browser/runtime";
import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Commit } from "../../src/runtime/change";
import type { Runner } from "../../src/runtime/runner";
import { Trace, type Span } from "../../src/runtime/trace";
import { Recovery, RECOVERY_IDLE_MS, type RecoveryLane } from "../../src/browser/recovery";
import { REMOTE_REPLICATE_ERROR_DELAY_MS, Replication } from "../../src/runtime/replicate";
import { remotePendingIsEmpty } from "../../src/runtime/rev";
import type { RemotePending, RemoteStartOptions, RemoteTick } from "../../src/storage/types";
import { withScriptedSocketServer } from "../testkit/socket";
import { RecordingIngress } from "../testkit/ingress";
import { at, fields, first, forged } from "../testkit/value";
import { FakeRecovery } from "../testkit/fake/recovery";
import { emptyRemoteTick, FakeRemote } from "../testkit/fake/remote";
import { settings } from "../testkit/merge/history";
import { FakeRunner, type RunnerDrawn } from "../testkit/fake/runner";
import type { StoreDrawn } from "../testkit/fake/store";

const tick = (overrides: Partial<RemoteTick>): RemoteTick => ({
  ...emptyRemoteTick(),
  pullAttempted: 1,
  pending: { inflight: 0, mutations: 0, refused: 0, scope: 0, settlements: 0, uploads: 0 },
  ...overrides,
});

const EMPTY_PENDING: RemotePending = {
  inflight: 0,
  mutations: 0,
  refused: 0,
  scope: 0,
  settlements: 0,
  uploads: 0,
};

const OWED_PENDING: RemotePending = { ...EMPTY_PENDING, scope: 1 };

/** A worker carrying only what the remote loop and the actor observer read. */
function workerState(
  overrides: {
    frames?: ConnectionFrame[];
    spans?: Span[];
    pull?: (localProgress: boolean) => Promise<RemoteTick>;
    connected?: boolean;
    eventGeneration?: number;
    networkOnline?: boolean;
    runner?: RunnerDrawn;
    store?: StoreDrawn;
  } = {},
): Worker {
  return withRemote(
    {
      page: workerPage(overrides),
      runner: overrides.runner ?? {
        local: { configured: false },
        invalidate: () => undefined,
        rerun: () => undefined,
        changes: { subscribe: () => () => undefined },
      },
      store: overrides.store ?? {
        remote: {
          close: async () => undefined,
          start: async () => undefined,
          pull: overrides.pull ?? (async () => tick({ pullAttempted: 0 })),
          identity: () => Promise.reject(new Error("worker remote double has no identity")),
          scope: { write: async () => undefined },
        },
      },
    },
    {
      eventGeneration: overrides.eventGeneration ?? 0,
      networkOnline: overrides.networkOnline ?? true,
      socket:
        (overrides.connected ?? true) ? { kind: "open", socket: fakeSocket() } : { kind: "idle" },
    },
  );
}

/** A recovery that records only the lane signals a test asserts on. */
function recoveryDouble(
  worker: Worker,
  record: { arms: string[]; disarms: string[]; storeChanges?: string[]; progress?: string[] },
): Recovery {
  return new FakeRecovery(worker, {
    arm: (lane: RecoveryLane) => {
      record.arms.push(lane);
      return () => record.disarms.push(lane);
    },
    changed: () => record.storeChanges?.push("store-change"),
    progress: (lane: RecoveryLane) => void record.progress?.push(lane),
  });
}

/** An open socket the remote can hold and close; `closes` counts the closes it received. */
function fakeSocket(): WebSocket & { closes: number } {
  const socket = { closes: 0, close: () => void (socket.closes += 1), readyState: 1 };
  return forged(socket);
}

/**
 * A remote whose transport is wired to a recording ingress, plus a signal for the moment it
 * gives up on its connection: the offline frame it reports when its open socket goes, which is
 * the one deterministic point at which a refused frame has landed and the socket is torn down.
 */
function createTestTransport(
  ingress: RecordingIngress,
): WorkerRemote["transport"] & { disconnected: Promise<void>; state: Worker } {
  let announce: (() => void) | undefined;
  const disconnected = new Promise<void>((resolve) => {
    announce = resolve;
  });
  const state = withRemote(
    {
      page: {
        frame: (frame) => {
          if (frame.replication?.status === "offline") announce?.();
        },
        observed: () => false,
        span: () => undefined,
      },
    },
    { ingress },
  );
  return Object.assign(state.remote.transport, { disconnected, state });
}

function pullRecovery() {
  const arms: string[] = [];
  const disarms: string[] = [];
  const state = workerState({});
  state.recovery = recoveryDouble(state, { arms, disarms });
  return { state, arms, disarms };
}

test("closing a connecting transport waits for open before closing its socket", async () => {
  const sockets = stubWebSocket();
  try {
    const transport = createTestTransport(new RecordingIngress());
    const connection = transport.connect({
      url: "ws://example.test",
      convexClientHeader: "convex-embedded-test",
    });
    const rejected = expect(connection).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_REPLICATION" }),
    );

    await transport.close();
    expect(sockets[0]?.close).not.toHaveBeenCalled();
    const socket = first(sockets);
    socket.readyState = StubSocket.OPEN;
    socket.onopen?.(forged({}));

    expect(socket.close).toHaveBeenCalledOnce();
    await rejected;
  } finally {
    vi.unstubAllGlobals();
  }
});

describe("remote transport over a real websocket", () => {
  test("hands every server frame to the actor's ingress", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = new RecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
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
      const ingress = new RecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);
      ingress.refuse();

      connection.send('{"type":"Ping","n":1}');

      await transport.disconnected;
      await expect(ingress.settled(1)).resolves.toEqual([
        { kind: "closed", reason: "the replication actor ended" },
      ]);
      const close = await connection.closed();
      expect(close).toEqual({ code: 1000, reason: "the replication actor ended" });
      expect(new TextEncoder().encode(close.reason).byteLength).toBeLessThanOrEqual(123);
    });
  });

  test("reconnects after a refusal and feeds the ingress again", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = new RecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);
      ingress.refuse();
      connection.send('{"type":"Ping","n":1}');
      await transport.disconnected;

      const restored = new RecordingIngress();
      const reconnected = createTestTransport(restored);
      await reconnected.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      (await server.connection(1)).send('{"type":"Ping","n":4}');

      await expect(restored.settled(1)).resolves.toEqual([
        { kind: "frame", message: '{"type":"Ping","n":4}' },
      ]);
      await reconnected.close();
    });
  });

  test("a frame received and a frame sent each tell recovery the socket is speaking", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = new RecordingIngress();
      const transport = createTestTransport(ingress);
      const active: string[] = [];
      transport.state.recovery = new FakeRecovery(transport.state, {
        active: () => void active.push("active"),
      });
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);
      active.length = 0;

      connection.send('{"type":"Ping","n":1}');
      await ingress.settled(1);
      expect(active).toEqual(["active"]);
      await transport.send({ message: '{"type":"Connect"}' });
      expect(active).toEqual(["active", "active"]);
      await transport.close();
    });
  });

  test("puts what it sends on the wire", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = createTestTransport(new RecordingIngress());
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);

      await transport.send({ message: '{"type":"Connect"}' });

      expect(await connection.waitForReceived(1)).toEqual(['{"type":"Connect"}']);
      await transport.close();
    });
  });

  test("refuses to send once the connection is gone", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = new RecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);

      connection.terminate(4_100, "deployment restarted");
      await expect(ingress.settled(1)).resolves.toEqual([
        { kind: "closed", reason: "deployment restarted" },
      ]);

      await expect(transport.send({ message: '{"type":"Ping"}' })).rejects.toThrow(
        expect.objectContaining({ code: "EMBEDDED_REPLICATION" }),
      );
    });
  });

  // The fake never fired `onclose` at all, so a server-initiated drop and the reconnect after it
  // were both unreachable from this file.
  /**
   * Law: an upload ends by its answer or by its socket going, never by how long it takes: its
   * request carries no deadline, and it is aborted as a replication failure exactly when the
   * socket it rode beside goes, whichever way it goes.
   */
  test("an upload is aborted by its socket's end and by nothing else", async () => {
    await hegel.testAsync(async (tc) => {
      const how = tc.draw(gs.sampledFrom(["server", "close", "answer"] as const));
      await withScriptedSocketServer(async (server) => {
        let signal: AbortSignal | undefined;
        let answer: (response: Response) => void = () => undefined;
        vi.stubGlobal("fetch", (_url: string, init: RequestInit) => {
          signal = init.signal ?? undefined;
          return new Promise<Response>((resolve, reject) => {
            answer = resolve;
            init.signal?.addEventListener("abort", () => reject(init.signal?.reason));
          });
        });
        try {
          const ingress = new RecordingIngress();
          const transport = createTestTransport(ingress);
          await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
          const connection = await server.connection(0);
          const upload = transport.upload({
            bytes: new Uint8Array([1]),
            localStorageId: "_storage|1",
            sha256: "",
            size: 1,
            uploadUrl: "http://u",
          });
          await until(() => signal !== undefined);
          expect(signal?.aborted, "no deadline aborts an upload").toBe(false);
          if (how === "answer") {
            answer(new Response(JSON.stringify({ storageId: "kg2" }), { status: 200 }));
            await expect(upload).resolves.toEqual({ storageId: "kg2" });
            await transport.close();
            return;
          }
          if (how === "server") {
            connection.terminate(4_100, "deployment restarted");
            await ingress.settled(1);
          } else await transport.close();
          expect(signal?.aborted, "the socket's end aborts the upload").toBe(true);
          await expect(upload).rejects.toMatchObject({ code: "EMBEDDED_REPLICATION" });
        } finally {
          vi.unstubAllGlobals();
        }
      });
    }, settings(6));
  });

  test("recovers a working connection after the server drops it", async () => {
    await withScriptedSocketServer(async (server) => {
      const ingress = new RecordingIngress();
      const transport = createTestTransport(ingress);
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      (await server.connection(0)).terminate(4_100, "deployment restarted");
      await expect(ingress.settled(1)).resolves.toEqual([
        { kind: "closed", reason: "deployment restarted" },
      ]);

      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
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
      const ingress = new RecordingIngress();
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
      const ingress = new RecordingIngress();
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
      let transport: ReturnType<typeof createTestTransport>;
      let wakes = 0;
      class RearmingIngress extends RecordingIngress {
        override wake(): void {
          wakes += 1;
          if (wakes === 1) transport.armWake({ delayMs: 10 });
        }
      }
      transport = createTestTransport(new RearmingIngress());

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
      const ingress = new RecordingIngress();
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
      const ingress = new RecordingIngress();
      const state = workerState();
      state.remote.ingress = ingress;
      const { transport } = state.remote;
      fields(state.store.remote).close = async () => {
        transport.armWake({ delayMs: 10 });
      };

      transport.armWake({ delayMs: 10 });
      await state.remote.close();
      await state.remote.close();
      vi.advanceTimersByTime(10);

      expect(ingress.signals).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  test("reports a connect failure rather than hanging when nothing is observed", async () => {
    const server = await (async () => {
      let captured = "";
      await withScriptedSocketServer(async (running) => {
        captured = running.url;
      });
      return captured;
    })();

    const transport = createTestTransport(new RecordingIngress());
    await expect(
      transport.connect({ url: server, convexClientHeader: "convex-embedded-test" }),
    ).rejects.toThrow();
  });
});

describe("remote tick activity", () => {
  test("every authoritative pending lane blocks convergence; a held refusal does not", () => {
    const empty = EMPTY_PENDING;
    expect(tick({}).pending).toEqual(empty);
    expect(remotePendingIsEmpty(empty)).toBe(true);
    expect(remotePendingIsEmpty(undefined)).toBe(false);
    for (const lane of Object.keys(empty)) {
      expect(remotePendingIsEmpty({ ...empty, [lane]: 1 })).toBe(lane === "refused");
    }
  });

  test("network loss invalidates and breaks the active socket before reconnect wake", () => {
    const frames: ConnectionFrame[] = [];
    const wakes: boolean[] = [];
    const socket = fakeSocket();
    const state = withRemote(
      { page: workerPage({ frames }) },
      {
        control: forged<Replication>({ wake: (immediate: boolean) => wakes.push(immediate) }),
        networkOnline: true,
        socket: { kind: "open", socket },
      },
    );

    state.remote.network.write(false);
    state.remote.network.write(true);

    expect(socket.closes).toBe(1);
    expect(state.remote.socket).toEqual({ kind: "invalidated", refused: false });
    expect(wakes).toEqual([true]);
    expect(frames).toEqual([
      { replication: { status: "offline" } },
      { replication: { status: "starting" } },
    ]);
  });

  test("defers a startup transport break until the actor wake exists", () => {
    const frames: ConnectionFrame[] = [];
    const socket = fakeSocket();
    const state = withRemote(
      { page: workerPage({ frames }) },
      { socket: { kind: "open", socket } },
    );

    state.remote.network.write(false);
    state.remote.network.write(true);

    expect(socket.closes).toBe(0);
    expect(state.remote.socket).toEqual({ kind: "invalidated", refused: false, socket });
    expect(frames.at(-1)).toEqual({ replication: { status: "starting" } });
  });

  test("a send on a transport with no open socket fails as replication", async () => {
    const state = withRemote({}, { networkOnline: true });
    await expect(state.remote.transport.send({ message: "{}" })).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_REPLICATION" }),
    );
  });

  test("a socket that opens while offline is held, not churned, until the hint clears", () => {
    const sockets = stubWebSocket();
    try {
      const state = withRemote({}, { networkOnline: true });

      state.remote.network.write(false);
      void state.remote.transport.connect({
        url: "ws://example.test",
        convexClientHeader: "convex-embedded-test",
      });
      const socket = first(sockets);
      socket.readyState = StubSocket.OPEN;
      socket.onopen?.(forged({}));
      socket.onopen?.(forged({}));

      expect(socket.close).not.toHaveBeenCalled();
      expect(state.remote.socket).toEqual({ kind: "invalidated", refused: true, socket });

      state.remote.network.write(true);
      expect(socket.close).toHaveBeenCalledOnce();
      expect(state.remote.socket).toEqual({ kind: "invalidated", refused: false });
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

/** A stand-in for the global `WebSocket` that stays connecting until a test opens it. */
class StubSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static sockets: StubSocket[] = [];
  readyState = StubSocket.CONNECTING;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onopen: ((event: Event) => void) | null = null;
  readonly close = vi.fn();

  constructor(_url: string) {
    StubSocket.sockets.push(this);
  }
}

/** Stubs the global `WebSocket` with {@link StubSocket}; returns the sockets constructed since. */
function stubWebSocket(): StubSocket[] {
  StubSocket.sockets = [];
  vi.stubGlobal("WebSocket", StubSocket);
  return StubSocket.sockets;
}

describe("the resident actor's observer", () => {
  test("carries the authoritative pending snapshot the worker reports idle from", () => {
    const state = workerState({});

    state.remote.observe(tick({ connected: true, pullAttempted: 0 }), 0);

    expect(state.remote.pending).toEqual(EMPTY_PENDING);
    expect(state.remote.frame).toEqual({ replication: { status: "online", sync: "idle" } });
  });

  test("reports a tick against a disconnected transport as starting, never idle", () => {
    const state = workerState({ connected: false });

    state.remote.observe(tick({ pullAttempted: 0 }), 0);

    expect(state.remote.frame).toEqual({ replication: { status: "starting" } });
  });

  test("network-only ticks do not mark a store change", () => {
    const storeChanges: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble(state, { arms: [], disarms: [], storeChanges });

    state.remote.observe(
      tick({
        changedRows: [{ table: "documents", id: "d", fields: [] }],
        received: 1,
        sent: 2,
        storeJobs: 3,
      }),
      0,
    );

    expect(storeChanges).toEqual([]);
  });

  test("an applied startup tick marks a store change despite error and pending work", () => {
    const storeChanges: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble(state, { arms: [], disarms: [], storeChanges });

    state.remote.observe(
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
    expect(state.remote.pending).toEqual(OWED_PENDING);
    expect(state.remote.frame).toMatchObject({ replication: { status: "error" } });
  });

  test("NAPI store-change callbacks do not double-signal through the fallback", () => {
    const storeChanges: string[] = [];
    const state = workerState({});
    state.remote.storeChanged = true;
    state.recovery = recoveryDouble(state, { arms: [], disarms: [], storeChanges });

    state.remote.observe(tick({ rowsApplied: 1 }), 0);

    expect(storeChanges).toEqual([]);
  });

  test("a superseded incarnation's tick reaches neither the projection nor the event stream", () => {
    const invalidated: string[][] = [];
    const state = workerState({
      eventGeneration: 3,
      runner: {
        invalidate: (tables: string[]) => invalidated.push(tables),
        rerun: () => undefined,
        changes: { subscribe: () => () => undefined },
      },
    });

    state.remote.observe(tick({ changedRows: [{ table: "documents", id: "d", fields: [] }] }), 2);

    expect(invalidated).toEqual([]);
    expect(state.remote.frame).toBeUndefined();
  });

  test("holds the pull lane only while the actor's own pending owes scope work", () => {
    const { state, arms, disarms } = pullRecovery();

    state.remote.observe(tick({ pending: OWED_PENDING, received: 1 }), 0);
    state.remote.observe(tick({ pending: OWED_PENDING, received: 1 }), 0);
    expect(arms).toEqual(["pull"]);

    state.remote.observe(tick({ connected: true, pullSnapshots: 1 }), 0);
    expect(disarms).toEqual(["pull"]);
  });

  test("an idle connected client is never armed for being quiet", () => {
    const { state, arms } = pullRecovery();

    state.remote.observe(tick({ connected: true, pullAttempted: 0 }), 0);

    expect(state.remote.pending).toEqual(EMPTY_PENDING);
    expect(arms).toEqual([]);
  });

  // The arm gates on the scope lane alone, never on pending being non-empty. A durable replay
  // blocked while online owns `pending.mutations` and waits on transport ingress rather than on the
  // loop, so arming for it declares a healthy client wedged once the idle deadline passes.
  test("a blocked replay's own pending never arms the pull lane", () => {
    const { state, arms } = pullRecovery();

    state.remote.observe(tick({ pending: { ...EMPTY_PENDING, mutations: 1 }, received: 1 }), 0);
    expect(arms).toEqual([]);

    state.remote.observe(tick({ pending: { ...EMPTY_PENDING, inflight: 1 }, received: 1 }), 0);
    expect(arms).toEqual([]);
  });

  // The other exclusion: a subscription whose result the store refused is held, not owed, so the
  // driver reports it as refused rather than as scope and the lane stays disarmed. A refusal that
  // outlives every other field's convergence would otherwise read as a wedged instance.
  test("a refused subscription is held out of the owed scope and does not arm the lane", () => {
    const { state, arms } = pullRecovery();
    const refused = { ...EMPTY_PENDING, refused: 1 };

    state.remote.observe(
      tick({ pending: refused, pullDiagnostics: 1, pullError: "apply failed" }),
      0,
    );
    expect(state.remote.pending).toEqual(refused);
    expect(arms).toEqual([]);
    state.remote.observe(tick({ pending: refused, pullSnapshots: 1 }), 0);
    expect(arms).toEqual([]);

    state.remote.observe(tick({ pending: OWED_PENDING, pullSnapshots: 1 }), 0);
    expect(arms).toEqual(["pull"]);
  });

  test("a tick with ingress signals pull-lane progress and a tick without does not", () => {
    const progress: string[] = [];
    const state = workerState({});
    state.recovery = recoveryDouble(state, { arms: [], disarms: [], progress });

    state.remote.observe(tick({ pullAttempted: 0, received: 1 }), 0);
    expect(progress).toEqual(["pull"]);

    state.remote.observe(tick({ pullAttempted: 1, sent: 4, storeJobs: 3 }), 0);
    expect(progress).toEqual(["pull"]);
  });

  test("a pull refusal is reported on its tick and the connection then reads as it is", () => {
    const spans: Span[] = [];
    const state = workerState({ spans });
    const refused = { ...EMPTY_PENDING, refused: 1 };

    state.remote.observe(
      tick({ connected: true, pending: refused, pullDiagnostics: 1, pullError: "apply failed" }),
      0,
    );
    expect(state.remote.frame).toEqual({
      replication: {
        error: { code: "EMBEDDED_REPLICATION", message: "apply failed" },
        status: "error",
      },
    });
    expect(spans.at(-1)).toMatchObject({
      attributes: { "pull.diagnostics": 1, error: "apply failed" },
      name: "remote.tick",
    });

    state.remote.observe(tick({ connected: true, pending: refused }), 0);
    expect(state.remote.frame).toEqual({ replication: { status: "online", sync: "idle" } });
  });

  test("a tick's settlements reach the page as span events", () => {
    const spans: Span[] = [];
    const state = workerState({ spans });

    state.remote.observe(
      tick({
        settlements: [
          {
            functionName: "documents:write",
            mutationId: "m1",
            outcome: "applied",
            retainedRevisions: [],
          },
          {
            code: "EMBEDDED_REJECTED",
            functionName: "documents:write",
            mutationId: "m2",
            outcome: "rejected",
            retainedRevisions: [],
          },
        ],
      }),
      0,
    );

    expect(spans.at(-1)?.events).toMatchObject([
      { attributes: { mutation: "m1", outcome: "applied" }, name: "settled" },
      {
        attributes: { mutation: "m2", outcome: "rejected", code: "EMBEDDED_REJECTED" },
        name: "settled",
      },
    ]);
  });
});

describe("a settlement's three decisions", () => {
  test("an admission refusal settles rejected with its typed law, apart from a domain rejection", () => {
    const spans: Span[] = [];
    const state = workerState({ spans });

    state.remote.observe(
      tick({
        settlements: [
          {
            functionName: "documents:write",
            mutationId: "refused",
            outcome: "rejected",
            code: "EMBEDDED_INADMISSIBLE",
            refusal: "limitExceeded",
            retainedRevisions: [],
          },
          {
            functionName: "documents:write",
            mutationId: "denied",
            outcome: "rejected",
            code: "EMBEDDED_REJECTED",
            retainedRevisions: [],
          },
        ],
      }),
      0,
    );

    const events = spans.at(-1)?.events ?? [];
    expect(events).toMatchObject([
      {
        attributes: {
          mutation: "refused",
          outcome: "rejected",
          code: "EMBEDDED_INADMISSIBLE",
          refusal: "limitExceeded",
        },
        name: "settled",
      },
      {
        attributes: { mutation: "denied", outcome: "rejected", code: "EMBEDDED_REJECTED" },
        name: "settled",
      },
    ]);
    expect(events[1]?.attributes).not.toHaveProperty("refusal");
  });
});

function loopRunner(): Runner {
  return new FakeRunner({
    invalidate: () => undefined,
    rerun: () => undefined,
    trace: new Trace("test"),
    changes: { subscribe: () => () => undefined },
  });
}

describe("the remote replication loop", () => {
  test("transport wakes stay remote-only while local events enter the upload lane", async () => {
    const pulls: boolean[] = [];
    const spans: Span[] = [];
    let emitRemoteWake: (() => void) | undefined;
    let emitChange: ((commit: Commit) => void) | undefined;
    const remote = new FakeRemote({
      pull: async (localProgress: boolean) => {
        pulls.push(localProgress);
        return tick({ pullAttempted: 0 });
      },
      scope: { write: async () => undefined },
    });
    const trace = new Trace("test");
    trace.subscribe((span) => spans.push(span));
    const runner = new FakeRunner({
      local: { configured: false },
      trace,
      changes: {
        subscribe: (listener: (commit: Commit) => void) => {
          emitChange = listener;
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
    });
    const control = new Replication(
      remote,
      runner,
      async () => undefined,
      () => undefined,
    );
    try {
      while (pulls.length < 1) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true]);

      emitRemoteWake?.();
      while (pulls.length < 2) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true, false]);

      emitChange?.({ change: Change.wholesale(["documents"]), source: "local" });
      while (pulls.length < 3) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true, false, true]);
      const ticks = spans.filter((span) => span.name === "remote.tick" && span.end === undefined);
      expect(ticks.map((span) => span.attributes.wake_count)).toEqual([0, 1, 1]);
    } finally {
      await control.stop();
    }
  });

  /**
   * Law (Order): a turn drains a bounded number of uploads, and a replay naming a file waits for
   * its upload, so while a turn shrinks the upload queue the loop runs again at once, carrying
   * local progress so the next turn drains too; a turn that leaves the queue empty or no shorter
   * ends the run, so a queue that cannot drain never spins the loop.
   */
  test("the loop runs again while each turn shrinks the upload queue", async () => {
    await hegel.testAsync(async (tc) => {
      const counts = tc.draw(
        gs.arrays(gs.integers({ minValue: 0, maxValue: 12 }), { minSize: 1, maxSize: 8 }),
      );
      vi.useFakeTimers();
      const pulls: boolean[] = [];
      const remote = new FakeRemote({
        pull: async (localProgress: boolean) => {
          const uploads = counts[pulls.length] ?? 0;
          pulls.push(localProgress);
          return tick({ pending: { ...EMPTY_PENDING, uploads } });
        },
        scope: { write: async () => undefined },
      });
      const runner = new FakeRunner({ local: { configured: false }, trace: new Trace("test") });
      const control = new Replication(
        remote,
        runner,
        async () => undefined,
        () => undefined,
      );
      try {
        for (let turn = 0; turn <= counts.length + 1; turn += 1) {
          await vi.advanceTimersByTimeAsync(0);
        }
        let expected = 1;
        let last = Number.POSITIVE_INFINITY;
        for (const count of counts) {
          if (count === 0 || count >= last) break;
          last = count;
          expected += 1;
        }
        expect(pulls).toHaveLength(Math.min(expected, counts.length + 1));
        expect(pulls.every((progress) => progress)).toBe(true);
      } finally {
        control.stop();
        vi.useRealTimers();
      }
    }, settings(100));
  });

  test("a resolved diagnostic turn retains local progress and later local events", async () => {
    vi.useFakeTimers();
    const pulls: boolean[] = [];
    let emitChange: ((commit: Commit) => void) | undefined;
    let releaseSecond!: () => void;
    const secondPull = new Promise<void>((resolve) => {
      releaseSecond = resolve;
    });
    const remote = new FakeRemote({
      pull: async (localProgress: boolean) => {
        pulls.push(localProgress);
        if (pulls.length === 2) await secondPull;
        return pulls.length === 1
          ? tick({ pullDiagnostics: 1, pullError: "query hydration timed out" })
          : tick({ pullAttempted: 0, pullSnapshots: 1 });
      },
      scope: { write: async () => undefined },
    });
    const runner = new FakeRunner({
      local: { configured: false },
      trace: new Trace("test"),
      changes: {
        subscribe: (listener: (commit: Commit) => void) => {
          emitChange = listener;
          return () => undefined;
        },
      },
    });
    const control = new Replication(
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

      emitChange?.({ change: Change.wholesale(["documents"]), source: "local" });
      releaseSecond();
      await vi.advanceTimersByTimeAsync(0);
      vi.runAllTicks();
      expect(pulls).toEqual([true, true, true]);
    } finally {
      await control.stop();
      vi.useRealTimers();
    }
  });

  test("a transport that reconnects ends the pull backoff and pulls at once", async () => {
    vi.useFakeTimers();
    let pulls = 0;
    const remote = new FakeRemote({
      pull: async () => {
        pulls += 1;
        if (pulls === 1) throw new Error("websocket is not connected");
        return tick({ pullAttempted: 0 });
      },
      scope: { write: async () => undefined },
    });
    const control = new Replication(
      remote,
      loopRunner(),
      async () => undefined,
      () => undefined,
    );
    try {
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toBe(1);

      control.tick(tick({ connected: true, pullAttempted: 0, reconnected: true }));
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toBe(2);
    } finally {
      await control.stop();
      vi.useRealTimers();
    }
  });

  test("a failed local-progress turn retains the upload claim for an immediate retry", async () => {
    const pulls: boolean[] = [];
    const remote = new FakeRemote({
      pull: async (localProgress: boolean) => {
        pulls.push(localProgress);
        if (pulls.length === 1) throw new Error("offline");
        return tick({ pullAttempted: 0 });
      },
      scope: { write: async () => undefined },
    });
    const control = new Replication(
      remote,
      loopRunner(),
      async () => undefined,
      () => undefined,
    );
    try {
      while (pulls.length < 1) await new Promise((resolve) => setTimeout(resolve, 0));
      control.wake(true);
      while (pulls.length < 2) await new Promise((resolve) => setTimeout(resolve, 0));
      expect(pulls).toEqual([true, true]);
    } finally {
      await control.stop();
    }
  });

  test("pull diagnostics retain backoff while new work wakes the loop", async () => {
    vi.useFakeTimers();
    let pulls = 0;
    const frames: ConnectionFrame[] = [];
    const spans: Span[] = [];
    const remote = new FakeRemote({
      pull: async () => {
        pulls += 1;
        return tick({
          pending: OWED_PENDING,
          pullDiagnostics: 1,
          pullError: "query hydration timed out",
        });
      },
      scope: { write: async () => undefined },
    });
    const runner = loopRunner();
    runner.trace.subscribe((span) => spans.push(span));
    const control = new Replication(
      remote,
      runner,
      async () => undefined,
      (frame) => frames.push(frame),
    );
    try {
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toBe(1);
      expect(frames.at(-1)).toEqual({
        replication: {
          error: { code: "EMBEDDED_REPLICATION", message: "query hydration timed out" },
          status: "error",
        },
      });
      expect(spans.at(-1)).toMatchObject({
        attributes: {
          error: "query hydration timed out",
          next_run_at: REMOTE_REPLICATE_ERROR_DELAY_MS,
        },
        name: "remote.tick",
      });

      for (let index = 0; index < 10; index += 1) control.wake();
      await vi.advanceTimersByTimeAsync(REMOTE_REPLICATE_ERROR_DELAY_MS - 1);
      expect(pulls).toBe(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(pulls).toBe(2);
    } finally {
      await control.stop();
      vi.useRealTimers();
    }
  });
});

describe("the browser loop over the shared remote schedule", () => {
  // A deployment that answers every turn with an error (a page mutation that keeps failing on
  // OCC under a burst of writes) leaves the loop backing off with the error on the connection;
  // a turn that never answers is waited for: no elapsed time ends the instance.
  test("a store whose pull turns keep failing backs off in error, and one that never answers is waited for; neither is ended", async () => {
    await hegel.testAsync(
      async (tc) => {
        const failures = tc.draw(gs.integers({ minValue: 1, maxValue: 6 }));
        const hangs = tc.draw(gs.booleans());
        const frames: ConnectionFrame[] = [];
        let turns = 0;
        const state = workerState({
          frames,
          pull: async () => {
            turns += 1;
            if (hangs && turns > failures) return new Promise<RemoteTick>(() => undefined);
            throw new Error("embedded:page failed: documents changed on every retry");
          },
        });
        const dead: Error[] = [];
        let rested: ConnectionFrame | undefined;
        vi.useFakeTimers({
          toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "performance"],
        });
        try {
          state.recovery = new Recovery(state, (error) => void dead.push(error));
          state.remote.observe(tick({ pending: OWED_PENDING, received: 1 }), 0);
          state.remote.loop();
          let waited = 0;
          while (turns <= failures || (hangs && waited < 2 * RECOVERY_IDLE_MS)) {
            await vi.advanceTimersByTimeAsync(1_000);
            waited = turns > failures ? waited + 1_000 : 0;
          }
          await vi.advanceTimersByTimeAsync(2 * RECOVERY_IDLE_MS);
          rested = frames.at(-1);
          state.remote.stop();
          state.recovery.close();
        } finally {
          vi.useRealTimers();
        }
        // A pull that never returns is waited for: no elapsed time ends the instance.
        expect(dead).toEqual([]);
        if (hangs) return;
        expect(rested?.replication?.status).toBe("error");
      },
      { testCases: 30, derandomize: true, database: hegel.Database.disabled },
    );
  }, 60_000);

  test("offline then online cannot idle until a socket opens again", async () => {
    const sockets = stubWebSocket();
    vi.useFakeTimers();
    try {
      const frames: ConnectionFrame[] = [];
      let releaseFirstPull!: () => void;
      let pulls = 0;
      const firstPull = new Promise<void>((resolve) => {
        releaseFirstPull = resolve;
      });
      const state = workerState({
        frames,
        eventGeneration: 7,
        networkOnline: true,
        pull: async () => {
          pulls += 1;
          if (pulls === 1) await firstPull;
          return tick({ pullAttempted: 0 });
        },
      });
      const held = state.remote.socket;

      state.remote.loop(7);
      await Promise.resolve();
      state.remote.network.write(false);
      state.remote.network.write(true);
      releaseFirstPull();
      await vi.advanceTimersByTimeAsync(20);

      expect(held.kind === "open" ? fields(held.socket).closes : undefined).toBe(1);
      expect(state.remote.socket).toEqual({ kind: "invalidated", refused: false });
      expect(frames).toContainEqual({ replication: { status: "offline" } });
      expect(frames).toContainEqual({ replication: { status: "starting" } });
      expect(frames).not.toContainEqual({ replication: { status: "online", sync: "idle" } });

      state.remote.wake(true);
      await vi.advanceTimersByTimeAsync(10);
      expect(frames).not.toContainEqual({ replication: { status: "online", sync: "idle" } });

      void state.remote.transport.connect({
        url: "ws://example.test",
        convexClientHeader: "convex-embedded-test",
      });
      first(sockets).readyState = StubSocket.OPEN;
      first(sockets).onopen?.(forged({}));
      state.remote.wake(true);
      await vi.advanceTimersByTimeAsync(20);
      state.remote.stop();

      expect(frames).toContainEqual({ replication: { status: "online", sync: "idle" } });
    } finally {
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  test("an online hint clears a failed pull backoff immediately", async () => {
    const spans: Span[] = [];
    let pulls = 0;
    const state = workerState({
      spans,
      connected: false,
      pull: async () => {
        pulls += 1;
        if (pulls === 1) throw new Error("network unavailable");
        return tick({ pullAttempted: 0 });
      },
    });

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(0);
      expect(spans).toContainEqual(
        expect.objectContaining({ name: "remote.tick", error: "network unavailable" }),
      );
      expect(pulls).toBe(1);

      state.remote.network.write(true);
      await vi.advanceTimersByTimeAsync(0);
      state.remote.stop();

      expect(pulls).toBe(2);
    } finally {
      vi.useRealTimers();
    }
  });

  test("the remote scheduler makes no attempts while offline and resumes on the online wake", async () => {
    const frames: ConnectionFrame[] = [];
    let pulls = 0;
    const state = workerState({
      frames,
      networkOnline: false,
      pull: async () => {
        pulls += 1;
        return tick({ pullAttempted: 0 });
      },
    });

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(20);
      state.remote.wake(true);
      await vi.advanceTimersByTimeAsync(20);

      expect(pulls).toBe(0);
      expect(frames).not.toContainEqual({ replication: { status: "online", sync: "idle" } });

      state.remote.network.write(true);
      await vi.advanceTimersByTimeAsync(0);
      state.remote.stop();

      expect(pulls).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });

  test("a turn that fails after an offline hint stays dormant and publicly offline", async () => {
    const frames: ConnectionFrame[] = [];
    let rejectPull: ((error: Error) => void) | undefined;
    let pulls = 0;
    const state = workerState({
      frames,
      networkOnline: true,
      pull: async () => {
        pulls += 1;
        if (pulls > 1) return tick({ pullAttempted: 0 });
        return await new Promise<RemoteTick>((_resolve, reject) => {
          rejectPull = reject;
        });
      },
    });

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toBe(1);
      state.remote.network.write(false);
      const offlineFrameIndex = frames.length - 1;
      rejectPull?.(new Error("network unavailable"));
      await vi.advanceTimersByTimeAsync(20);

      expect(pulls).toBe(1);
      expect(frames.at(-1)).toEqual({ replication: { status: "offline" } });
      expect(frames.slice(offlineFrameIndex)).not.toContainEqual({
        replication: { status: "starting" },
      });

      state.remote.network.write(true);
      await vi.advanceTimersByTimeAsync(0);
      state.remote.stop();

      expect(pulls).toBe(2);
    } finally {
      vi.useRealTimers();
    }
  });

  // A recurring failure is the state the page shows, with its message: a loop that read every
  // failed turn as another restart left an unauthenticated runtime forever "starting".
  test("a failure that recurs is reported with its message instead of another restart", async () => {
    const frames: ConnectionFrame[] = [];
    let pulls = 0;
    const state = workerState({
      frames,
      connected: false,
      pull: async () => {
        pulls += 1;
        throw new Error("UNAUTHENTICATED");
      },
    });
    const failed = () =>
      frames.filter(
        (frame) =>
          frame.replication?.status === "error" &&
          frame.replication.error.message === "UNAUTHENTICATED",
      ).length;

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(0);
      expect(failed()).toBe(1);

      state.remote.network.write(true);
      expect(frames.at(-1)).toEqual({ replication: { status: "starting" } });
      await vi.advanceTimersByTimeAsync(0);
      expect(failed()).toBeGreaterThanOrEqual(2);
      expect(frames.at(-1)).toEqual({
        replication: {
          error: { code: "EMBEDDED_REPLICATION", message: "UNAUTHENTICATED" },
          status: "error",
        },
      });
      state.remote.stop();
    } finally {
      vi.useRealTimers();
    }
    expect(pulls).toBeGreaterThanOrEqual(2);
  });

  test("sleeps while idle and wakes when the authorized query scope changes", async () => {
    let pulls = 0;
    const remote = {
      pull: async () => {
        pulls += 1;
        return tick({ pullAttempted: 0 });
      },
      scope: { write: async (_scope: { hold: unknown[]; release: unknown[] }) => undefined },
    };
    const state = workerState({ store: { remote } });

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(20);
      const idlePulls = pulls;
      await vi.advanceTimersByTimeAsync(550);
      expect(pulls).toBe(idlePulls);

      await remote.scope.write({ hold: [], release: [] });
      await vi.advanceTimersByTimeAsync(0);
      state.remote.stop();

      expect(pulls).toBe(idlePulls + 1);
    } finally {
      vi.useRealTimers();
    }
  });

  test("a local commit withdraws the idle claim until the actor answers", async () => {
    const frames: ConnectionFrame[] = [];
    const state = workerState({
      frames,
      pull: async () => tick({ connected: true, pullAttempted: 0 }),
      runner: { invalidate: () => undefined, rerun: () => undefined },
    });

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(20);
      expect(frames).toContainEqual({ replication: { status: "online", sync: "idle" } });

      state.trace.publish(commitSpan("local", ["documents"]));

      expect(state.remote.pending).toBeUndefined();
      expect(frames.at(-1)).toEqual({ replication: { status: "online", sync: "queued" } });
      state.remote.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  // The turn in flight when the commit lands carries a `pending` snapshot that predates it, and the
  // worker installs that snapshot over the withdrawn one — so after the turn returns nothing in the
  // state says work is owed. The commit survives only because the wake it raised mid-turn is
  // remembered and re-run, which is what the second pull here is.
  test("a local commit landing mid-pull is not cancelled by that pull's drained snapshot", async () => {
    const listeners: Array<(commit: Commit) => void> = [];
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
      runner: {
        invalidate: () => undefined,
        rerun: () => undefined,
        changes: {
          subscribe: (listener: (commit: Commit) => void) => {
            listeners.push(listener);
            return () => undefined;
          },
        },
      },
    });

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toBe(1);
      state.trace.publish(commitSpan("local", ["documents"]));
      for (const listener of listeners)
        listener({ change: Change.wholesale(["documents"]), source: "local" });
      expect(state.remote.pending).toBeUndefined();

      releasePull();
      await vi.advanceTimersByTimeAsync(0);
      state.remote.stop();
    } finally {
      vi.useRealTimers();
    }

    expect(state.remote.pending).toEqual(EMPTY_PENDING);
    expect(pulls).toBe(2);
  });

  test("stops pulling after a deployment mismatch while leaving the local runtime open", async () => {
    const frames: ConnectionFrame[] = [];
    const spans: Span[] = [];
    let pulls = 0;
    const state = workerState({
      frames,
      spans,
      pull: async () => {
        pulls += 1;
        throw new EmbeddedError(
          "EMBEDDED_PROTOCOL_MISMATCH",
          "remote deployment mismatch: embedded:pull failed: Embedded protocol 5 is not supported.",
        );
      },
      runner: { invalidate: () => undefined, rerun: () => undefined },
    });
    const stops: string[] = [];
    const { trace } = state;
    const subscribe = trace.subscribe.bind(trace);
    trace.subscribe = (listener) => {
      const stop = subscribe(listener);
      return () => {
        stops.push("trace");
        stop();
      };
    };

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(20);
    } finally {
      vi.useRealTimers();
    }

    expect(pulls).toBe(1);
    expect(stops).toEqual(["trace"]);
    expect(state.remote.control?.state).toBe("stopped");
    expect(frames).toContainEqual({
      replication: {
        error: {
          code: "EMBEDDED_REPLICATION",
          message:
            "remote deployment mismatch: embedded:pull failed: Embedded protocol 5 is not supported.",
        },
        status: "error",
      },
    });
    expect(spans.filter((span) => span.name === "remote.retry")).toEqual([]);

    state.remote.stop();
  });

  test("stops pulling and asks its owner to reopen when a page commit is indeterminate", async () => {
    const frames: ConnectionFrame[] = [];
    let pulls = 0;
    const state = workerState({
      frames,
      pull: async () => {
        pulls += 1;
        throw new IndeterminateMutationError(
          "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed",
        );
      },
    });
    const reopened: unknown[] = [];
    state.reopen = (error) => reopened.push(error);

    vi.useFakeTimers();
    try {
      state.remote.loop();
      await vi.advanceTimersByTimeAsync(0);
    } finally {
      vi.useRealTimers();
    }
    expect(state.remote.control?.state).toBe("stopped");

    expect(pulls).toBe(1);
    expect(reopened).toHaveLength(1);
    expect(frames).toContainEqual({
      replication: {
        error: {
          code: "EMBEDDED_COMMIT_INDETERMINATE",
          message: "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed",
        },
        status: "error",
      },
    });
    state.remote.stop();
  });
});

const RESTART_REMOTE = {
  authFetchToken: false,
  convexClientHeader: "convex-embedded-test",
  contractId: "sha256:test-contract",
  moduleGraphHash: "modules",
  schemaHash: "schema",
  url: "https://example.convex.cloud",
};

/** A worker the real start path can run against, so each incarnation opens its own transport. */
function restartableState(ingress: RecordingIngress, starts: RemoteStartOptions[] = []): Worker {
  return withRemote({
    runner: {
      local: { configured: false },
      upload: async () => ({ storageId: "" }),
      invalidate: () => undefined,
      rerun: () => undefined,
      changes: { subscribe: () => () => undefined },
    },
    store: {
      binding: {
        remoteIngress: ingress,
        remoteRun: async () => new Promise<void>(() => undefined),
      },
      remote: {
        close: async () => undefined,
        identity: async () => ({ identity: null, contractId: "test" }),
        pull: async () => tick({ pullAttempted: 0 }),
        scope: { write: async () => undefined },
        start: async (options: RemoteStartOptions) => {
          starts.push(options);
        },
      },
    },
  });
}

test("worker remote ticks preserve coalesced wake counters", async () => {
  const spans: Span[] = [];
  let pulls = 0;
  const state = workerState({
    spans,
    pull: async () => {
      pulls++;
      return tick({ connected: true });
    },
  });
  state.remote.loop();
  try {
    while (pulls < 1) await new Promise((resolve) => setTimeout(resolve, 0));
    state.remote.wake();
    while (pulls < 2) await new Promise((resolve) => setTimeout(resolve, 0));
    expect(
      spans.some((span) => span.name === "remote.tick" && span.attributes.wake_count === 1),
    ).toBe(true);
  } finally {
    state.remote.stop();
  }
});

test("startup teardown cancels a wake armed during remote close", async () => {
  vi.useFakeTimers();
  try {
    const ingress = new RecordingIngress();
    const state = restartableState(ingress);
    const remote = fields(state.store.remote);
    remote.start = async () => {
      throw new Error("startup failed");
    };
    remote.close = async () => {
      state.remote.transport.armWake({ delayMs: 10 });
    };

    await state.remote.ensure(RESTART_REMOTE, () => undefined);
    vi.advanceTimersByTime(10);
    expect(ingress.signals).toEqual([]);

    await state.remote.close();
    vi.advanceTimersByTime(10);
    expect(ingress.signals).toEqual([]);
  } finally {
    vi.useRealTimers();
  }
});

test("a restart keeps the adopted configuration, so a different one is still refused", async () => {
  vi.useFakeTimers();
  try {
    const ingress = new RecordingIngress();
    const state = restartableState(ingress);
    fields(at(state.store, "binding")).remoteRun = async () => undefined;

    await state.remote.ensure(RESTART_REMOTE, () => undefined);
    await vi.advanceTimersByTimeAsync(0);

    expect(state.remote.adopt({ ...RESTART_REMOTE, url: "https://other.convex.cloud" })).toBe(
      false,
    );
    await state.remote.close();
  } finally {
    vi.useRealTimers();
  }
});

test("a resident actor with an indeterminate commit asks its owner to reopen, not restart", async () => {
  const ingress = new RecordingIngress();
  const starts: RemoteStartOptions[] = [];
  const state = restartableState(ingress, starts);
  const reopened: unknown[] = [];
  state.reopen = (error) => reopened.push(error);
  fields(at(state.store, "binding")).remoteRun = async () => {
    throw new IndeterminateMutationError(
      "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed",
    );
  };

  vi.useFakeTimers();
  try {
    await state.remote.ensure(RESTART_REMOTE, () => undefined);
    await vi.advanceTimersByTimeAsync(700);
  } finally {
    vi.useRealTimers();
  }

  expect(starts).toHaveLength(1);
  expect(state.remote.retrying).toBe(false);
  expect(reopened).toHaveLength(1);
  await state.remote.close();
});

test("equivalent attaches during resident close start one replacement actor", async () => {
  const ingress = new RecordingIngress();
  const starts: RemoteStartOptions[] = [];
  const state = restartableState(ingress, starts);
  let release: (() => void) | undefined;
  const closed = new Promise<void>((resolve) => {
    release = resolve;
  });
  fields(state.store.remote).close = async () => await closed;

  const closing = state.remote.close();
  const first = state.remote.ensure({ ...RESTART_REMOTE }, () => undefined);
  const second = state.remote.ensure({ ...RESTART_REMOTE }, () => undefined);
  release?.();
  await Promise.all([closing, first, second]);

  expect(starts).toHaveLength(1);
  expect(state.remote.active).toBe(true);
  await state.remote.close();
});

test("a stopped connection cannot break the socket the next incarnation opens", async () => {
  const sockets = stubWebSocket();
  try {
    const ingress = new RecordingIngress();
    const starts: RemoteStartOptions[] = [];
    const state = restartableState(ingress, starts);
    const closes = () => ingress.signals.filter((signal) => signal.kind === "closed").length;

    await state.remote.ensure(RESTART_REMOTE, () => undefined);
    expect(starts[0]).toMatchObject({ convexClientHeader: "convex-embedded-test" });
    expect(starts[0]).not.toHaveProperty("clientId");
    state.remote.network.write(false);
    void state.remote.transport.connect({
      url: "ws://example.test",
      convexClientHeader: "convex-embedded-test",
    });
    first(sockets).readyState = StubSocket.OPEN;
    first(sockets).onopen?.(forged({}));
    await state.remote.close();
    await state.remote.ensure(RESTART_REMOTE, () => undefined);
    const opened = closes();

    state.remote.network.write(true);

    expect(closes()).toBe(opened);
    expect(first(sockets).close).toHaveBeenCalledOnce();
    await state.remote.close();
  } finally {
    vi.unstubAllGlobals();
  }
});
