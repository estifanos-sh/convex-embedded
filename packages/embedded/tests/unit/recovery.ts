import { withRemote, workerPage } from "../testkit/runtime";
import { describe, expect, test } from "vitest";

import {
  WAL_WRITE_IDLE_MS,
  StoreRecovery,
  Watchdog,
  WATCHDOG_IDLE_MS,
  remoteTickChangesStore,
  walWriteDue,
  type RecoveryHost,
  type RecoveryTimer,
} from "../../src/browser/recovery";
import { deferred } from "../../src/lib/promise";
import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import type { RemoteTick } from "../../src/storage/types";
import { LeaderRuntime, type LeaderRecoveryHooks } from "../../src/browser/coordinator/leader";
import { WorkerCommand, WorkerEvent, type WorkerResponse } from "../../src/browser/protocol";
import { createRemoteTransport, type WorkerState } from "../../src/browser/runtime";
import { withScriptedSocketServer } from "../testkit/socket";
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

function runShortTurns(recovery: StoreRecovery, timer: FakeTimer, turns: number[]): void {
  for (const turn of turns) {
    const disarmTurn = recovery.arm("pull");
    timer.advance(turn);
    disarmTurn();
  }
}

function recoveryWorkerState(runner: Partial<WorkerState["runner"]>): WorkerState {
  return withRemote({
    opfs: { closeAll: () => undefined },
    runner,
    stops: new Map(),
    store: { close: async () => undefined },
  });
}

function recoveryLeader(runtime: WorkerState): LeaderRuntime {
  return new LeaderRuntime({
    epoch: "leader",
    fence: "1",
    identity: { storageId: "documents" } as never,
    runtime,
    scope: "scope",
    storagePath: "documents.db",
  });
}

async function recoveryAfterShortTurns(): Promise<{
  calls: string[];
  recovery: StoreRecovery;
  timer: FakeTimer;
}> {
  const timer = new FakeTimer();
  const { calls, host } = recordingHost(timer);
  const recovery = new StoreRecovery(host, { timer, walWriteIdleMs: 10_000_000 });
  recovery.arm("pull");
  runShortTurns(recovery, timer, [8_000, 8_000, 4_000]);
  await drainMicrotasks();
  return { calls, recovery, timer };
}

describe("Watchdog", () => {
  test("abandons a lane after the idle deadline with no progress", () => {
    const timer = new FakeTimer();
    const suspects: string[] = [];
    const watchdog = new Watchdog((lane) => suspects.push(lane), WATCHDOG_IDLE_MS, timer);

    watchdog.arm("pull");
    timer.advance(WATCHDOG_IDLE_MS - 1);
    expect(suspects).toEqual([]);
    timer.advance(1);

    expect(suspects).toEqual(["pull"]);
    expect(watchdog.isSuspect).toBe(true);
  });

  test("progress resets the deadline for an armed lane", () => {
    const timer = new FakeTimer();
    const suspects: string[] = [];
    const watchdog = new Watchdog((lane) => suspects.push(lane), WATCHDOG_IDLE_MS, timer);

    watchdog.arm("push");
    timer.advance(WATCHDOG_IDLE_MS - 1_000);
    watchdog.progress();
    timer.advance(WATCHDOG_IDLE_MS - 1_000);
    expect(suspects).toEqual([]);

    timer.advance(1_000);
    expect(suspects).toEqual(["push"]);
  });

  test("progress in one lane cannot mask another wedged lane", () => {
    const timer = new FakeTimer();
    const suspects: string[] = [];
    const watchdog = new Watchdog((lane) => suspects.push(lane), WATCHDOG_IDLE_MS, timer);

    watchdog.arm("pull");
    watchdog.arm("push");
    timer.advance(WATCHDOG_IDLE_MS - 1_000);
    watchdog.progress("push");
    timer.advance(1_000);

    expect(suspects).toEqual(["pull"]);
  });

  test("a disarmed lane never fires and stops the poller when idle", () => {
    const timer = new FakeTimer();
    const suspects: string[] = [];
    const watchdog = new Watchdog((lane) => suspects.push(lane), WATCHDOG_IDLE_MS, timer);

    const disarm = watchdog.arm("wal-write");
    expect(timer.activeIntervals).toBe(1);
    disarm();
    expect(timer.activeIntervals).toBe(0);
    timer.advance(WATCHDOG_IDLE_MS * 2);

    expect(suspects).toEqual([]);
  });

  test("latches so a single wedge fires once until reset", () => {
    const timer = new FakeTimer();
    const suspects: string[] = [];
    const watchdog = new Watchdog((lane) => suspects.push(lane), WATCHDOG_IDLE_MS, timer);

    watchdog.arm("pull");
    timer.advance(WATCHDOG_IDLE_MS);
    timer.tick();
    timer.tick();
    expect(suspects).toEqual(["pull"]);

    watchdog.reset();
    expect(watchdog.isSuspect).toBe(false);
    watchdog.arm("push");
    timer.advance(WATCHDOG_IDLE_MS);
    expect(suspects).toEqual(["pull", "push"]);
  });

  test("late disarm after a reset is a harmless no-op", () => {
    const timer = new FakeTimer();
    const watchdog = new Watchdog(() => undefined, WATCHDOG_IDLE_MS, timer);
    const disarm = watchdog.arm("pull");
    watchdog.reset();
    expect(() => disarm()).not.toThrow();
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

describe("walWriteDue", () => {
  const base = { lastActivityAt: 0, lastWalWriteAt: 0, now: 0, remoteBusy: false };

  test("fires after the idle window since drain and last WAL write", () => {
    expect(walWriteDue({ ...base, now: WAL_WRITE_IDLE_MS })).toBe(true);
  });

  test("holds while the push queue or a pull is still in flight", () => {
    expect(walWriteDue({ ...base, now: WAL_WRITE_IDLE_MS, remoteBusy: true })).toBe(false);
  });

  test("holds until the store has been idle for the whole window", () => {
    expect(
      walWriteDue({ ...base, lastActivityAt: WAL_WRITE_IDLE_MS - 1, now: WAL_WRITE_IDLE_MS }),
    ).toBe(false);
  });

  test("holds until the window elapses since the last WAL write", () => {
    expect(
      walWriteDue({ ...base, lastWalWriteAt: WAL_WRITE_IDLE_MS - 1, now: WAL_WRITE_IDLE_MS }),
    ).toBe(false);
  });
});

/** A recording host that lets a test drive terminal, reconnect, and WAL-write outcomes. */
function recordingHost(timer: FakeTimer, overrides: Partial<RecoveryHost> = {}) {
  const calls: string[] = [];
  const host: RecoveryHost = {
    emitDegraded: () => calls.push("degraded"),
    emitRemoteError: () => calls.push("remote-error"),
    closeRemoteSocket: () => calls.push("close-socket"),
    deadInstance: () => calls.push("dead"),
    walWrite: async () => {
      calls.push("wal-write");
    },
    ...overrides,
  };
  return { calls, host };
}

describe("StoreRecovery", () => {
  test("constructs without a WAL interval", () => {
    const timer = new FakeTimer();
    const { host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    expect(timer.activeIntervals).toBe(0);
    recovery.dispose();
  });

  test("coalesces activity into one WAL interval", () => {
    const timer = new FakeTimer();
    const { host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.onStoreChange();
    recovery.onStoreChange();
    recovery.onRemoteActive();
    recovery.onRemoteSettled();

    expect(timer.activeIntervals).toBe(1);
    recovery.dispose();
  });

  test("a commit that reports the WAL past its bound checkpoints as the next job, without a timer", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.onStoreChange(false);
    await drainMicrotasks();
    expect(calls).toEqual([]);

    recovery.onStoreChange(true);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);
    expect(timer.now()).toBe(0);

    recovery.onStoreChange(true);
    recovery.onStoreChange(true);
    await drainMicrotasks();
    expect(calls, "demands raised while a checkpoint is in flight coalesce into it").toEqual([
      "wal-write",
      "wal-write",
    ]);
    recovery.dispose();
  });

  test("a successful WAL write disarms until later activity", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, {
      timer,
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.onStoreChange();
    timer.advance(10);
    await drainMicrotasks();

    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    timer.advance(100);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);

    recovery.onStoreChange();
    expect(timer.activeIntervals).toBe(1);
    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write", "wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    recovery.dispose();
  });

  test("remote activity postpones a WAL write without adding a ticker", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, {
      timer,
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.onRemoteActive();
    expect(timer.activeIntervals).toBe(0);
    timer.advance(100);
    await drainMicrotasks();
    expect(calls).not.toContain("wal-write");

    recovery.onRemoteSettled();
    expect(timer.activeIntervals).toBe(0);
    recovery.onStoreChange();
    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    recovery.dispose();
  });

  test("an unresolved WAL write is not duplicated across timer periods", async () => {
    const timer = new FakeTimer();
    const write = deferred<void>();
    const { calls, host } = recordingHost(timer, {
      walWrite: async () => {
        calls.push("wal-write");
        return write.promise;
      },
    });
    const recovery = new StoreRecovery(host, {
      timer,
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.onStoreChange();
    timer.advance(10);
    timer.advance(10);
    timer.advance(10);
    await drainMicrotasks();

    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervalsWithPeriod(10)).toBe(1);
    write.resolve();
    await drainMicrotasks();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(0);
    recovery.dispose();
  });

  test("activity during a WAL write keeps one ticker armed", async () => {
    const timer = new FakeTimer();
    const write = deferred<void>();
    const { host } = recordingHost(timer, {
      walWrite: async () => write.promise,
    });
    const recovery = new StoreRecovery(host, {
      timer,
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.onStoreChange();
    timer.advance(10);
    recovery.onStoreChange();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(1);

    recovery.dispose();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(0);
    write.resolve();
    await drainMicrotasks();
    expect(timer.activeIntervalsWithPeriod(10)).toBe(0);
  });

  test("a failed WAL write remains paced for retry", async () => {
    const timer = new FakeTimer();
    let writes = 0;
    const { calls, host } = recordingHost(timer, {
      walWrite: async () => {
        writes += 1;
        calls.push("wal-write");
        if (writes === 1) throw new Error("write failed");
      },
    });
    const recovery = new StoreRecovery(host, {
      timer,
      walWriteIdleMs: 10,
      walWritePollMs: 10,
    });

    recovery.onStoreChange();
    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write"]);
    expect(timer.activeIntervals).toBe(1);

    timer.advance(10);
    await drainMicrotasks();
    expect(calls).toEqual(["wal-write", "wal-write"]);
    expect(timer.activeIntervals).toBe(0);
    recovery.dispose();
  });

  test("dispose clears the WAL interval", () => {
    const timer = new FakeTimer();
    const { host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.onStoreChange();
    expect(timer.activeIntervals).toBe(1);
    recovery.dispose();
    recovery.dispose();
    expect(timer.activeIntervals).toBe(0);
  });

  test("a wedged lane terminates instead of opening a second store in the same worker", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.arm("pull");
    timer.advance(WATCHDOG_IDLE_MS - 1);
    recovery.transportActive();
    timer.advance(1);
    await drainMicrotasks();

    expect(calls).toEqual(["degraded", "dead"]);
    expect(calls).not.toContain("close-socket");
    recovery.dispose();
  });

  test("an offline transport-silent lane is still supervised after reconnect interruption", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer, walWriteIdleMs: 10_000_000 });

    recovery.arm("pull");
    timer.advance(WATCHDOG_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toContain("remote-error");
    expect(calls).toContain("close-socket");
    expect(calls).not.toContain("degraded");
    expect(calls).not.toContain("dead");

    timer.advance(WATCHDOG_IDLE_MS);
    await drainMicrotasks();
    expect(calls).toContain("degraded");
    expect(calls).toContain("dead");
    recovery.dispose();
  });

  test("an offline remote-start hang reconnects instead of rebuilding", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.arm("remote-start");
    timer.advance(WATCHDOG_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toContain("close-socket");
    expect(calls).toContain("remote-error");
    expect(calls).not.toContain("degraded");
    expect(calls).not.toContain("dead");
    recovery.dispose();
  });

  test("a store-side remote-start hang behind a live transport is terminal", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.arm("remote-start");
    timer.advance(WATCHDOG_IDLE_MS - 1);
    recovery.transportActive();
    timer.advance(1);
    await drainMicrotasks();

    expect(calls).toContain("dead");
    expect(calls).not.toContain("close-socket");
    recovery.dispose();
  });

  test("a stale-generation thread error from a terminated pool is ignored", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.reportThreadError(recovery.remoteGeneration + 1);
    await drainMicrotasks();
    expect(calls).toEqual([]);

    recovery.reportThreadError(recovery.remoteGeneration);
    await drainMicrotasks();
    expect(calls).toContain("dead");
    recovery.dispose();
  });

  test("a terminal instance ignores later watchdog activity", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer });

    recovery.arm("wal-write");
    timer.advance(WATCHDOG_IDLE_MS);
    await drainMicrotasks();
    recovery.reportThreadError();
    timer.advance(WATCHDOG_IDLE_MS);
    await drainMicrotasks();

    expect(calls.filter((call) => call === "dead")).toHaveLength(1);
    recovery.dispose();
  });

  test("a lane armed for outstanding work survives repeated short turns and is still supervised", async () => {
    const { calls, recovery } = await recoveryAfterShortTurns();

    expect(calls).toContain("remote-error");
    expect(calls).toContain("close-socket");
    expect(calls).not.toContain("degraded");
    expect(calls).not.toContain("dead");
    recovery.dispose();
  });

  test("the same repeated short turns over a live transport are terminal on the second suspect", async () => {
    const { calls, recovery, timer } = await recoveryAfterShortTurns();
    expect(calls).not.toContain("dead");

    runShortTurns(recovery, timer, [8_000, 8_000, 3_000]);
    recovery.transportActive();
    timer.advance(1_000);
    await drainMicrotasks();

    expect(calls).toEqual(["remote-error", "close-socket", "degraded", "dead"]);
    recovery.dispose();
  });

  test("re-arming the lane per turn resets its deadline so it could never expire", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer, walWriteIdleMs: 10_000_000 });

    for (let turn = 0; turn < 6; turn += 1) {
      const disarmTurn = recovery.arm("pull");
      timer.advance(8_000);
      disarmTurn();
    }
    await drainMicrotasks();

    expect(calls).toEqual([]);
    recovery.dispose();
  });

  test("a push-only session clears remoteBusy so a WAL write paces", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer, walWritePollMs: WAL_WRITE_IDLE_MS });

    recovery.onStoreChange();
    recovery.onRemoteActive();
    timer.advance(WAL_WRITE_IDLE_MS * 2);
    await drainMicrotasks();
    expect(calls).not.toContain("wal-write");

    recovery.onRemoteSettled();
    timer.advance(WAL_WRITE_IDLE_MS);
    await drainMicrotasks();
    expect(calls).toContain("wal-write");
    recovery.dispose();
  });

  test("paces a WAL write once the store has drained and gone idle", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer, walWritePollMs: WAL_WRITE_IDLE_MS });

    recovery.onStoreChange();
    timer.advance(WAL_WRITE_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toContain("wal-write");
    recovery.dispose();
  });

  test("does not write the WAL while remote work is in flight", async () => {
    const timer = new FakeTimer();
    const { calls, host } = recordingHost(timer);
    const recovery = new StoreRecovery(host, { timer, walWritePollMs: WAL_WRITE_IDLE_MS });

    recovery.onStoreChange();
    recovery.onRemoteActive();
    timer.advance(WAL_WRITE_IDLE_MS * 3);
    await drainMicrotasks();

    expect(calls).not.toContain("wal-write");
    recovery.dispose();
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
    return createRemoteTransport(
      30_000,
      () => undefined,
      ingress,
      () => undefined,
      async () => ({ storageId: "" }),
    );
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

  function fakeRecovery(): { recovery: StoreRecovery; bump: () => void } {
    let generation = 0;
    const recovery = {
      get remoteGeneration() {
        return generation;
      },
      arm: () => () => undefined,
      onStoreChange: () => undefined,
      onRemoteActive: () => undefined,
      progress: () => undefined,
      reportThreadError: () => undefined,
      transportActive: () => undefined,
    } as unknown as StoreRecovery;
    return { bump: () => (generation += 1), recovery };
  }

  function remoteStartState(calls: string[], startGate: Promise<void>): WorkerState {
    const state = withRemote({
      opfs: { closeAll: () => undefined },
      runner: {
        local: { configured: false },
        upload: async () => ({ storageId: "" }),
        changes: { subscribe: () => () => undefined },
      },
      stops: new Map(),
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
    const gate = deferred<void>();
    const { bump, recovery } = fakeRecovery();
    const state = remoteStartState(calls, gate.promise);
    state.recovery = recovery;

    const ready = state.remote.ensure(remoteOptions, false, () => undefined);
    bump();
    gate.resolve();
    await ready;

    expect(calls).toEqual(["start"]);
    expect(state.remote.stop).toBeUndefined();
  });

  test("a stopped startup cannot install identity or a remote loop in the next event generation", async () => {
    const calls: string[] = [];
    const frames: ConnectionFrame[] = [];
    const gate = deferred<void>();
    const state = remoteStartState(calls, gate.promise);
    state.page = workerPage({ frames });

    const ready = state.remote.ensure(remoteOptions, false, () => undefined);
    expect(state.remote.eventGeneration).toBe(1);
    await state.remote.close();
    expect(state.remote.eventGeneration).toBe(2);
    const framesAfterStop = frames.length;
    gate.resolve();
    await ready;

    expect(calls).toEqual(["start", "close"]);
    expect(frames).toHaveLength(framesAfterStop);
    expect(state.remote.stop).toBeUndefined();
  });

  test("a stale continuation after a failed start neither closes the replacement remote nor schedules a retry", async () => {
    const calls: string[] = [];
    const gate = deferred<void>();
    gate.promise.catch(() => undefined);
    const { bump, recovery } = fakeRecovery();
    const state = remoteStartState(calls, gate.promise);
    state.recovery = recovery;

    const ready = state.remote.ensure(remoteOptions, false, () => undefined);
    bump();
    gate.reject(new Error("wedged instance"));
    await ready;

    expect(calls).not.toContain("close");
    expect(state.remote.retrying).toBe(false);
  });

  test("a retryable startup failure reports connecting backoff instead of terminal error", async () => {
    const calls: string[] = [];
    const frames: ConnectionFrame[] = [];
    const spans: Span[] = [];
    const gate = deferred<void>();
    gate.promise.catch(() => undefined);
    const state = remoteStartState(calls, gate.promise);
    state.page = workerPage({ frames, spans });

    const ready = state.remote.ensure(remoteOptions, false, () => undefined);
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
      if (message.op === WorkerEvent.AuthTokenRequest) requests.push(message.authRequestId);
    };

    const first = state.remote.ensure(options, false, post);
    await Promise.resolve();
    expect(requests).toHaveLength(1);
    await state.remote.close();
    await first;

    const second = state.remote.ensure(options, false, post);
    await Promise.resolve();
    expect(requests).toHaveLength(2);
    expect(requests[1]).toBeGreaterThan(requests[0]!);

    state.remote.auth.result({
      authRequestId: requests[0]!,
      id: 1,
      op: WorkerCommand.AuthTokenResult,
      runnerId: "runner",
      token: "stale",
    });
    expect(state.remote.auth.pending(requests[1]!)).toBe(true);
    state.remote.auth.result({
      authRequestId: requests[1]!,
      id: 2,
      op: WorkerCommand.AuthTokenResult,
      runnerId: "runner",
      token: "fresh",
    });
    await second;

    expect(tokens).toEqual(["fresh"]);
    await state.remote.close();
  });
});

describe("dead-instance fast-fail", () => {
  const idleHooks: LeaderRecoveryHooks = {
    closeRemoteSocket: () => undefined,
    onDeadInstance: () => undefined,
  };

  function deadLeader(): { leader: LeaderRuntime; runtime: WorkerState; ran: string[] } {
    const ran: string[] = [];
    const runtime = recoveryWorkerState({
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
    const recovery = leader.enableRecovery(idleHooks);
    recovery.reportThreadError();
    return { leader, ran, runtime };
  }

  test("publishes a failed local frame before asking the page to dispose", async () => {
    const order: string[] = [];
    const runtime = recoveryWorkerState({});
    const leader = recoveryLeader(runtime);
    leader.addLocalRunner({
      activeMutations: 0,
      id: "client",
      observed: false,
      post: (response) => {
        if (response.op === WorkerEvent.Connection && response.frame.local !== undefined) {
          order.push(`local:${response.frame.local.status}`);
        }
      },
      remoteConfigured: true,
      watches: new Map(),
      workerId: "worker",
    });
    const recovery = leader.enableRecovery({
      ...idleHooks,
      onDeadInstance: () => order.push("page-dispose"),
    });

    recovery.reportThreadError();
    await drainMicrotasks();

    expect(order.at(-1)).toBe("page-dispose");
    expect(order.slice(0, -1)).toContain("local:failed");
    await leader.close();
  });

  test.each([
    { kind: "query", command: { id: 1, name: "docs:list", op: WorkerCommand.Query } },
    {
      kind: "mutation",
      command: { id: 2, mutationId: "m1", name: "docs:add", op: WorkerCommand.Mutation },
    },
  ])(
    "rejects a fresh $kind promptly with the sticky root error, never running it",
    async ({ kind, command }) => {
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
        args: {},
        runnerId: "runner",
        ...command,
      } as never);

      const result = responses.find(
        (response) => response.op === WorkerEvent.Result && response.id === command.id,
      ) as Extract<WorkerResponse, { op: typeof WorkerEvent.Result }> | undefined;
      expect(result?.error?.message).toBe("embedded store instance wedged on wal-write lane");
      expect(ran).not.toContain(kind);
      await leader.close();
    },
  );
});

async function drainMicrotasks(): Promise<void> {
  for (let index = 0; index < 5; index += 1) await Promise.resolve();
}
