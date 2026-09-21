import { withRemote, workerPage } from "../testkit/runtime";
import { describe, expect, test } from "vitest";

import {
  WAL_WRITE_IDLE_MS,
  Recovery,
  RECOVERY_IDLE_MS,
  remoteTickChangesStore,
  type RecoveryOptions,
  type RecoveryTimer,
} from "../../src/browser/recovery";
import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import type { RemoteTick } from "../../src/storage/types";
import { Leader } from "../../src/browser/coordinator/leader";
import type { WorkerResponse } from "../../src/browser/protocol";
import type { Worker } from "../../src/browser/runtime";
import { withScriptedSocketServer } from "../testkit/socket";
import { forged } from "../testkit/value";
import { createRecordingIngress, type RecordingIngress } from "../testkit/ingress";

/** Controllable clock + interval registry driven by hand, matching the outbox test style. */
class FakeTimer implements RecoveryTimer {
  private clock = 0;
  private nextHandle = 1;
  private readonly intervals = new Map<number, { callback: () => void; ms: number }>();

  now(): number {
    return this.clock;
  }

  interval(callback: () => void, ms: number): () => void {
    const handle = this.nextHandle++;
    this.intervals.set(handle, { callback, ms });
    return () => this.intervals.delete(handle);
  }

  /** Advances the clock and fires every registered interval once per elapsed period. */
  advance(ms: number): void {
    this.clock += ms;
    this.fireIntervals();
  }

  /** Fires all registered intervals without moving the clock. */
  tick(): void {
    this.fireIntervals();
  }

  private fireIntervals(): void {
    for (const interval of Array.from(this.intervals.values())) interval.callback();
  }

  get activeIntervals(): number {
    return this.intervals.size;
  }

  activeIntervalsWithPeriod(ms: number): number {
    return Array.from(this.intervals.values()).filter((interval) => interval.ms === ms).length;
  }
}

function recoveryWorker(runner: Partial<Worker["runner"]>): Worker {
  return withRemote({
    runner,
    store: { close: async () => undefined },
  });
}

function recoveryLeader(runtime: Worker): Leader {
  return new Leader(
    runtime,
    { epoch: "leader", fence: "1" },
    {
      identity: forged({ storageId: "documents" }),
      storagePath: "documents.db",
      workerId: "worker",
    },
  );
}

describe("recovery lanes", () => {
  test("tells a wedge once the idle deadline passes with no progress", () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("pull");
    timer.advance(RECOVERY_IDLE_MS - 1);
    expect(calls).toEqual([]);
    timer.advance(1);

    expect(calls).toEqual(["reconnect"]);
    expect(recovery.state.kind).toBe("armed");
  });

  test("progress resets the deadline for a held lane", () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("remote-start");
    timer.advance(RECOVERY_IDLE_MS - 1_000);
    recovery.progress("remote-start");
    timer.advance(RECOVERY_IDLE_MS - 1_000);
    expect(calls).toEqual([]);

    timer.advance(1_000);
    expect(calls).toEqual(["reconnect"]);
  });

  test("progress in one lane cannot mask another wedged lane", () => {
    const { calls, errors, recovery, timer } = recordingRecovery();

    recovery.arm("pull");
    recovery.arm("remote-start");
    timer.advance(RECOVERY_IDLE_MS - 1_000);
    recovery.progress("remote-start");
    timer.advance(1_000);

    expect(calls).toEqual(["degraded", "dead"]);
    expect(errors).toEqual(["embedded store instance wedged on pull lane"]);
  });

  test("a disarmed lane never fires and stops the poller when idle", () => {
    const { calls, recovery, timer } = recordingRecovery();

    const disarm = recovery.arm("wal-write");
    expect(timer.activeIntervals).toBe(1);
    disarm();
    expect(timer.activeIntervals).toBe(0);
    expect(recovery.state.kind).toBe("idle");
    timer.advance(RECOVERY_IDLE_MS * 2);

    expect(calls).toEqual([]);
  });

  test("a lane already held keeps its older deadline and its own disarm", () => {
    const { calls, recovery, timer } = recordingRecovery();

    const first = recovery.arm("pull");
    timer.advance(RECOVERY_IDLE_MS / 2);
    const second = recovery.arm("pull");
    second();
    timer.advance(RECOVERY_IDLE_MS / 2);
    expect(calls).toEqual(["reconnect"]);

    first();
    expect(recovery.state.kind).toBe("idle");
  });
});

describe("remoteTickChangesStore", () => {
  const base: RemoteTick = {
    changedResults: [],
    changedTables: [],
    pullAttempted: 0,
    pullChangesApplied: 0,
    pullDiagnostics: 0,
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
  };

  test.each(["pullSnapshots", "pullChangesApplied", "rowsApplied", "pushAccepted", "pushed"])(
    "recognizes %s as a store change",
    (field) => {
      expect(remoteTickChangesStore({ ...base, [field]: 1 })).toBe(true);
    },
  );

  test.each(["settlements", "changedResults", "retainedRevisions"])(
    "recognizes %s as a store change",
    (field) => {
      expect(remoteTickChangesStore({ ...base, [field]: [{}] })).toBe(true);
    },
  );

  test.each(["received", "sent", "storeJobs", "pullAttempted"])(
    "ignores %s without store application",
    (field) => {
      expect(remoteTickChangesStore({ ...base, [field]: 1 })).toBe(false);
    },
  );

  test("ignores connection-only changes", () => {
    expect(remoteTickChangesStore({ ...base, connected: true, reconnected: true })).toBe(false);
  });
});

/**
 * A recovery over a sketched worker, recording what it does to the worker: a reconnect is the
 * replication error it reports, a degrade the failed local frame, a WAL write the store's, and
 * `dead` the abandon it asks for.
 */
function recordingRecovery(options: RecoveryOptions & { checkpoint?: () => Promise<void> } = {}): {
  calls: string[];
  errors: string[];
  recovery: Recovery;
  timer: FakeTimer;
} {
  const calls: string[] = [];
  const errors: string[] = [];
  const timer = options.timer instanceof FakeTimer ? options.timer : new FakeTimer();
  const worker = withRemote({
    page: {
      frame: (frame) => {
        if (frame.local?.status === "failed") calls.push("degraded");
        if (frame.replication?.status === "error") calls.push("reconnect");
      },
      observed: () => false,
      settled: () => undefined,
      span: () => undefined,
    },
    store: {
      wal: {
        write:
          options.checkpoint ??
          (async () => {
            calls.push("wal-write");
          }),
      },
    },
  });
  const recovery = new Recovery(
    worker,
    (error) => {
      calls.push("dead");
      errors.push(error.message);
    },
    { ...options, timer },
  );
  return { calls, errors, recovery, timer };
}

describe("Recovery", () => {
  test("constructs without a WAL interval", () => {
    const { recovery, timer } = recordingRecovery();

    expect(timer.activeIntervals).toBe(0);
    recovery.close();
  });

  test("coalesces activity into one WAL interval", () => {
    const { recovery, timer } = recordingRecovery();

    recovery.changed();
    recovery.changed();
    recovery.busy(true);
    recovery.busy(false);

    expect(timer.activeIntervals).toBe(1);
    recovery.close();
  });

  test("a commit that reports the WAL past its bound checkpoints as the next job, without a timer", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.changed(false);
    await drainMicrotasks();
    expect(calls).toEqual([]);

    recovery.changed(true);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);
    expect(timer.now()).toBe(0);

    recovery.changed(true);
    recovery.changed(true);
    await drainMicrotasks();
    expect(calls, "demands raised while a checkpoint is in flight coalesce into it").toEqual([
      "wal-write",
      "wal-write",
    ]);
    recovery.close();
  });

  test("a successful WAL write disarms until later activity", async () => {
    const { calls, recovery, timer } = recordingRecovery({
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.changed();
    timer.advance(10);
    await drainMicrotasks();

    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    timer.advance(100);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);

    recovery.changed();
    expect(timer.activeIntervals).toBe(1);
    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write", "wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    recovery.close();
  });

  test("remote activity postpones a WAL write without adding a ticker", async () => {
    const { calls, recovery, timer } = recordingRecovery({
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.busy(true);
    expect(timer.activeIntervals).toBe(0);
    timer.advance(100);
    await drainMicrotasks();
    expect(calls).not.toContain("wal-write");

    recovery.busy(false);
    expect(timer.activeIntervals).toBe(0);
    recovery.changed();
    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    recovery.close();
  });

  test("an unresolved WAL write is not duplicated across timer periods", async () => {
    const write = Promise.withResolvers<void>();
    const { calls, recovery, timer } = recordingRecovery({
      checkpoint: async () => {
        calls.push("wal-write");
        return write.promise;
      },
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.changed();
    timer.advance(10);
    timer.advance(10);
    timer.advance(10);
    await drainMicrotasks();

    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervalsWithPeriod(10)).toBe(1);
    write.resolve();
    await drainMicrotasks();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(0);
    recovery.close();
  });

  test("activity during a WAL write keeps one ticker armed", async () => {
    const write = Promise.withResolvers<void>();
    const { recovery, timer } = recordingRecovery({
      checkpoint: async () => write.promise,
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.changed();
    timer.advance(10);
    recovery.changed();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(1);

    recovery.close();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(0);
    write.resolve();
    await drainMicrotasks();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(0);
  });

  test("a failed WAL write remains paced for retry", async () => {
    let writes = 0;
    const calls: string[] = [];
    const { recovery, timer } = recordingRecovery({
      checkpoint: async () => {
        writes += 1;
        calls.push("wal-write");
        if (writes === 1) throw new Error("write failed");
      },
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.changed();
    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervals).toBe(1);

    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write", "wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    recovery.close();
  });

  test("dispose clears the WAL interval", () => {
    const { recovery, timer } = recordingRecovery();

    recovery.changed();
    expect(timer.activeIntervals).toBe(1);
    recovery.close();
    recovery.close();
    expect(timer.activeIntervals).toBe(0);
  });

  test("a wedged lane terminates instead of opening a second store in the same worker", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("pull");
    timer.advance(RECOVERY_IDLE_MS - 1);
    recovery.active();
    timer.advance(1);
    await drainMicrotasks();

    expect(calls).toEqual(["degraded", "dead"]);
    expect(calls).not.toContain("reconnect");
    recovery.close();
  });

  test("an offline transport-silent lane is still supervised after reconnect interruption", async () => {
    const { calls, recovery, timer } = recordingRecovery({ walWriteIdleMs: 10_000_000 });

    recovery.arm("pull");
    timer.advance(RECOVERY_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toContain("reconnect");
    expect(calls).not.toContain("degraded");
    expect(calls).not.toContain("dead");

    timer.advance(RECOVERY_IDLE_MS);
    await drainMicrotasks();
    expect(calls).toContain("degraded");
    expect(calls).toContain("dead");
    recovery.close();
  });

  test("an offline remote-start hang reconnects instead of rebuilding", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("remote-start");
    timer.advance(RECOVERY_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toContain("reconnect");
    expect(calls).not.toContain("degraded");
    expect(calls).not.toContain("dead");
    recovery.close();
  });

  test("a store-side remote-start hang behind a live transport is terminal", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("remote-start");
    timer.advance(RECOVERY_IDLE_MS - 1);
    recovery.active();
    timer.advance(1);
    await drainMicrotasks();

    expect(calls).toContain("dead");
    expect(calls).not.toContain("reconnect");
    recovery.close();
  });

  test("a terminal instance ignores later watchdog activity", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("wal-write");
    timer.advance(RECOVERY_IDLE_MS);
    await drainMicrotasks();
    recovery.crashed();
    timer.advance(RECOVERY_IDLE_MS);
    await drainMicrotasks();

    expect(calls.filter((call) => call === "dead")).toHaveLength(1);
    recovery.close();
  });

  test("re-arming the lane per turn resets its deadline so it could never expire", async () => {
    const { calls, recovery, timer } = recordingRecovery({ walWriteIdleMs: 10_000_000 });

    for (let turn = 0; turn < 6; turn += 1) {
      const disarmTurn = recovery.arm("pull");
      timer.advance(8_000);
      disarmTurn();
    }
    await drainMicrotasks();

    expect(calls).toEqual([]);
    recovery.close();
  });

  test("a push-only session clears remoteBusy so a WAL write paces", async () => {
    const { calls, recovery, timer } = recordingRecovery({ walWritePollMs: WAL_WRITE_IDLE_MS });

    recovery.changed();
    recovery.busy(true);
    timer.advance(WAL_WRITE_IDLE_MS * 2);
    await drainMicrotasks();
    expect(calls).not.toContain("wal-write");

    recovery.busy(false);
    timer.advance(WAL_WRITE_IDLE_MS);
    await drainMicrotasks();
    expect(calls).toContain("wal-write");
    recovery.close();
  });

  test("paces a WAL write once the store has drained and gone idle", async () => {
    const { calls, recovery, timer } = recordingRecovery({ walWritePollMs: WAL_WRITE_IDLE_MS });

    recovery.changed();
    timer.advance(WAL_WRITE_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toContain("wal-write");
    recovery.close();
  });

  test("does not write the WAL while remote work is in flight", async () => {
    const { calls, recovery, timer } = recordingRecovery({ walWritePollMs: WAL_WRITE_IDLE_MS });

    recovery.changed();
    recovery.busy(true);
    timer.advance(WAL_WRITE_IDLE_MS * 3);
    await drainMicrotasks();

    expect(calls).not.toContain("wal-write");
    recovery.close();
  });
});

describe("remote transport connect lifecycle", () => {
  /**
   * A socket stuck in CONNECTING, kept only so the same bodies also run without a observed server.
   *
   * @remarks
   *  — every test in this suite runs against this stand-in *and* against a real
   * `WebSocket` opened at the scripted loopback server, so the stand-in can never be the more
   * permissive of the two.
   */
  class FakeWebSocket {
    static readonly OPEN = 1;
    onclose: ((event: unknown) => void) | null = null;
    onerror: (() => void) | null = null;
    onmessage: ((event: unknown) => void) | null = null;
    onopen: (() => void) | null = null;
    readyState = 0;
    close(): void {}
  }

  async function overFakeSocket(exercise: (url: string) => Promise<void>): Promise<void> {
    const scope = globalThis as { WebSocket?: unknown };
    const original = scope.WebSocket;
    scope.WebSocket = FakeWebSocket;
    try {
      await exercise("wss://example.convex.cloud");
    } finally {
      scope.WebSocket = original;
    }
  }

  async function overRealSocket(exercise: (url: string) => Promise<void>): Promise<void> {
    await withScriptedSocketServer(async (server) => {
      await exercise(server.url);
    });
  }

  function connectTransport(ingress: RecordingIngress) {
    return withRemote({}, { ingress }).remote.transport;
  }

  describe.each([
    { name: "a stand-in socket", over: overFakeSocket },
    { name: "a real socket", over: overRealSocket },
  ])("over $name", ({ over }) => {
    test("close during a pending connect settles the connect promise", async () => {
      await over(async (url) => {
        const ingress = createRecordingIngress();
        const transport = connectTransport(ingress);
        const connecting = transport.connect({ url });
        await transport.close();
        await expect(connecting).rejects.toThrow(/closed during connect/);
        await expect(ingress.settled(1)).resolves.toEqual([
          { kind: "closed", reason: "client closed" },
        ]);
      });
    });

    test("a superseding connect settles the previous pending connect", async () => {
      await over(async (url) => {
        const transport = connectTransport(createRecordingIngress());
        const first = transport.connect({ url });
        const second = transport.connect({ url });
        await expect(first).rejects.toThrow(/superseded/);
        second.catch(() => undefined);
        await transport.close();
        await expect(second).rejects.toThrow(/closed during connect/);
      });
    });
  });
});

describe("stale-generation start continuation", () => {
  const remoteOptions = {
    authFetchToken: false,
    moduleGraphHash: "modules",
    contractId: "sha256:test-contract",
    schemaHash: "schema",
    url: "https://example.convex.cloud",
  };

  function remoteStartState(calls: string[], startGate: Promise<void>): Worker {
    const state = withRemote({
      runner: {
        local: { configured: false },
        upload: async () => ({ storageId: "" }),
        changes: { subscribe: () => () => undefined },
      },
      store: {
        binding: {
          remoteIngress: createRecordingIngress(),
          remoteRun: async () => new Promise<void>(() => undefined),
        },
        remote: {
          close: async () => {
            calls.push("close");
          },
          identity: async () => {
            calls.push("identity");
          },
          pull: async () => {
            calls.push("pull");
          },
          start: async () => {
            calls.push("start");
            await startGate;
          },
        },
      },
    });
    return state;
  }

  test("a stale continuation after a successful start does not start a second loop", async () => {
    const calls: string[] = [];
    const gate = Promise.withResolvers<void>();
    const state = remoteStartState(calls, gate.promise);

    const ready = state.remote.ensure(remoteOptions, () => undefined);
    state.abandon();
    gate.resolve();
    await ready;

    expect(calls).toEqual(["start"]);
    expect(state.remote.control).toBeUndefined();
  });

  test("a stopped startup cannot install identity or a remote loop in the next event generation", async () => {
    const calls: string[] = [];
    const frames: ConnectionFrame[] = [];
    const gate = Promise.withResolvers<void>();
    const state = remoteStartState(calls, gate.promise);
    state.page = workerPage({ frames });

    const ready = state.remote.ensure(remoteOptions, () => undefined);
    expect(state.remote.eventGeneration).toBe(1);
    await state.remote.close();
    expect(state.remote.eventGeneration).toBe(2);
    const framesAfterStop = frames.length;
    gate.resolve();
    await ready;

    expect(calls).toEqual(["start", "close"]);
    expect(frames).toHaveLength(framesAfterStop);
    expect(state.remote.control).toBeUndefined();
  });

  test("a stale continuation after a failed start neither closes the replacement remote nor schedules a retry", async () => {
    const calls: string[] = [];
    const gate = Promise.withResolvers<void>();
    gate.promise.catch(() => undefined);
    const state = remoteStartState(calls, gate.promise);

    const ready = state.remote.ensure(remoteOptions, () => undefined);
    state.abandon();
    gate.reject(new Error("wedged instance"));
    await ready;

    expect(calls).not.toContain("close");
    expect(state.remote.retrying).toBe(false);
  });

  test("a retryable startup failure reports connecting backoff instead of terminal error", async () => {
    const calls: string[] = [];
    const frames: ConnectionFrame[] = [];
    const spans: Span[] = [];
    const gate = Promise.withResolvers<void>();
    gate.promise.catch(() => undefined);
    const state = remoteStartState(calls, gate.promise);
    state.page = workerPage({ frames, spans });

    const ready = state.remote.ensure(remoteOptions, () => undefined);
    gate.reject(new Error("network unavailable"));
    await ready;

    expect(frames.at(-1)).toEqual({ replication: { status: "starting" } });
    expect(frames).not.toContainEqual(
      expect.objectContaining({ replication: expect.objectContaining({ status: "error" }) }),
    );
    expect(spans.filter((span) => span.end !== undefined).map((span) => span.name)).toEqual([
      "remote.attach",
      "remote.retry",
    ]);
    expect(spans.at(-1)).toMatchObject({
      attributes: { attempt: 1, next_run_at: expect.any(Number) },
      error: "network unavailable",
    });
    expect(state.remote.retrying).toBe(true);
    await state.remote.close();
  });

  test("a retired auth response cannot satisfy the next remote generation", async () => {
    const requests: number[] = [];
    const tokens: Array<string | null> = [];
    const state = remoteStartState([], Promise.resolve());
    state.store.remote!.start = async (options) => {
      tokens.push((await options.auth?.({ forceRefreshToken: false })) ?? null);
    };
    const options = { ...remoteOptions, authFetchToken: true };
    const post = (message: WorkerResponse) => {
      if (message.op === "auth") requests.push(message.authRequestId);
    };

    const first = state.remote.ensure(options, post);
    await Promise.resolve();
    expect(requests).toHaveLength(1);
    await state.remote.close();
    await first;

    const second = state.remote.ensure(options, post);
    await Promise.resolve();
    expect(requests).toHaveLength(2);
    expect(requests[1]).toBeGreaterThan(requests[0]!);

    state.remote.auth.result({
      authRequestId: requests[0]!,
      id: 1,
      op: "auth",
      runnerId: "runner",
      token: "stale",
    });
    expect(state.remote.auth.pending(requests[1]!)).toBe(true);
    state.remote.auth.result({
      authRequestId: requests[1]!,
      id: 2,
      op: "auth",
      runnerId: "runner",
      token: "fresh",
    });
    await second;

    expect(tokens).toEqual(["fresh"]);
    await state.remote.close();
  });
});

describe("dead-instance fast-fail", () => {
  function deadLeader(): { leader: Leader; runtime: Worker; ran: string[] } {
    const ran: string[] = [];
    const runtime = recoveryWorker({
      query: async () => {
        ran.push("query");
        return null;
      },
      mutation: async () => {
        ran.push("mutation");
        return null;
      },
      changes: { subscribe: () => () => undefined },
    });
    const leader = recoveryLeader(runtime);
    leader.enableRecovery(() => undefined).crashed();
    return { leader, ran, runtime };
  }

  test("publishes a failed local frame before asking the page to dispose", async () => {
    const order: string[] = [];
    const runtime = recoveryWorker({});
    const leader = recoveryLeader(runtime);
    leader.attach({
      activeMutations: 0,
      id: "client",
      observed: false,
      post: (response) => {
        if (response.op === "connection" && response.frame.local !== undefined) {
          order.push(`local:${response.frame.local.status}`);
        }
      },
      remoteConfigured: true,
      watches: new Map(),
      workerId: "worker",
    });
    const recovery = leader.enableRecovery(() => order.push("page-dispose"));

    recovery.crashed();
    await drainMicrotasks();

    expect(order.at(-1)).toBe("page-dispose");
    expect(order.slice(0, -1)).toContain("local:failed");
    await leader.close();
  });

  test.each([
    { kind: "query", id: 1, args: ["docs:list", {}, {}] },
    { kind: "mutation", id: 2, args: ["docs:add", {}, { mutationId: "m1" }] },
  ] as const)(
    "rejects a fresh $kind promptly with the sticky root error, never running it",
    async ({ kind, id, args }) => {
      const { leader, ran, runtime } = deadLeader();
      await drainMicrotasks();
      expect(runtime.abandoned).toBe(true);

      const responses: WorkerResponse[] = [];
      const client = {
        activeMutations: 0,
        id: "client",
        observed: false,
        post: (response: WorkerResponse) => responses.push(response),
        remoteConfigured: true,
        watches: new Map(),
        workerId: "worker",
      };
      await leader.handle(client, {
        args: [...args],
        id,
        op: "call",
        path: kind,
        runnerId: "runner",
      });

      const result = responses.find(
        (response) => response.op === "result" && response.id === id,
      ) as Extract<WorkerResponse, { op: "result" }> | undefined;
      expect(result?.error?.message).toBe("embedded store instance wedged on wal-write lane");
      expect(ran).not.toContain(kind);
      await leader.close();
    },
  );
});

async function drainMicrotasks(): Promise<void> {
  for (let index = 0; index < 5; index += 1) await Promise.resolve();
}
