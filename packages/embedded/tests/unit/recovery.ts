import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";

import { emptyRemoteTick } from "../testkit/fake/remote";
import { until, withRemote, workerPage } from "../testkit/runtime";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import {
  RECOVERY_POLL_MS,
  Recovery,
  RECOVERY_IDLE_MS,
  type RecoveryOptions,
} from "../../src/browser/recovery";
import { remoteTickChangesStore } from "../../src/runtime/rev";
import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import { Leader } from "../../src/browser/coordinator/leader";
import type { WorkerResponse } from "../../src/browser/protocol";
import type { WorkerRemote } from "../../src/browser/remote";
import type { Worker } from "../../src/browser/runtime";
import { withScriptedSocketServer } from "../testkit/socket";
import { forged } from "../testkit/value";
import { RecordingIngress } from "../testkit/ingress";
import { settings } from "../testkit/merge/history";

/**
 * The recovery's clock and intervals under vitest's fake timers: `advance` moves both, and
 * `activeIntervals` counts the poll it holds while a lane is armed.
 */
const timer = {
  advance: (ms: number) => vi.advanceTimersByTime(ms),
  get activeIntervals(): number {
    return vi.getTimerCount();
  },
};

function fakeTimers(): void {
  beforeEach(() => {
    vi.useFakeTimers({
      toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "performance"],
    });
  });
  afterEach(() => {
    vi.useRealTimers();
  });
}

function recoveryWorker(runner: Partial<Worker["runner"]>): Worker {
  return withRemote({
    runner,
    store: { close: async () => undefined },
  });
}

function recoveryLeader(runtime: Worker, onDead: (error: Error) => void = () => undefined): Leader {
  return new Leader(
    runtime,
    { fence: "1", leaderId: "worker" },
    { identity: forged({ storageId: "documents" }), storagePath: "documents.db" },
    onDead,
  );
}

describe("recovery lanes", () => {
  fakeTimers();

  /**
   * Law: elapsed time never ends the instance. Under any drawn arms, disarms, progress and waits
   * up to many idle intervals, no lane is ever abandoned; a socket silent for the idle interval
   * under a held hosted lane is closed once for that hold, the first held of them in order, and
   * the WAL lane never reconnects; once no lane is held the poller stops.
   */
  test("elapsed time never ends the instance, and a silent socket under a hosted lane reconnects once", () => {
    const lanes = ["pull", "remote-start", "wal-write"] as const;
    type Lane = (typeof lanes)[number];
    hegel.test((tc) => {
      vi.useFakeTimers({
        toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "performance"],
      });
      try {
        const { calls, recovery, timer } = recordingRecovery();
        let now = 0;
        let transport = 0;
        const held = new Map<Lane, { reconnected: boolean; disarm: () => void }>();
        let reconnects = 0;
        const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
        for (let step = 0; step < steps; step += 1) {
          const lane = tc.draw(gs.sampledFrom(lanes));
          switch (tc.draw(gs.sampledFrom(["arm", "disarm", "progress", "wait"] as const))) {
            case "arm": {
              const disarm = recovery.arm(lane);
              if (!held.has(lane)) held.set(lane, { reconnected: false, disarm });
              break;
            }
            case "disarm":
              held.get(lane)?.disarm();
              held.delete(lane);
              if (held.size === 0) {
                expect(timer.activeIntervals).toBe(0);
                expect(recovery.state.kind).toBe("idle");
              }
              break;
            case "progress":
              recovery.progress(lane);
              transport = now;
              break;
            case "wait":
              for (
                let left = tc.draw(
                  gs.integers({ minValue: 1, maxValue: 10 * (RECOVERY_IDLE_MS / 1_000) }),
                );
                left > 0;
                left -= 1
              ) {
                timer.advance(1_000);
                now += 1_000;
                if (now - transport < RECOVERY_IDLE_MS) continue;
                const silent = lanes.find(
                  (name) => name !== "wal-write" && held.get(name)?.reconnected === false,
                );
                const kept = silent === undefined ? undefined : held.get(silent);
                if (kept !== undefined) {
                  kept.reconnected = true;
                  reconnects += 1;
                }
              }
          }
          expect(calls).toEqual(Array.from({ length: reconnects }, () => "reconnect"));
        }
      } finally {
        vi.useRealTimers();
      }
    }, settings(300));
  });
});

describe("recovery traps", () => {
  const trapping = [
    "unreachable executed",
    "memory access out of bounds",
    "null function or function signature mismatch",
    "indirect call to null",
    "panicked at src/lib.rs",
    "RuntimeError: x",
  ];
  const ordinary = ["ordinary", "the socket closed"];

  /**
   * A WebAssembly trap reaching the worker global fails the instance at once with the panic the
   * artifact wrote to stderr, else the trap's own message, by every way it arrives: an `error`
   * event's or an unhandled rejection's `WebAssembly.RuntimeError`, this realm's or one named so
   * from another, and an `error` event with no error object at all, which is an uncaught error of
   * one of the store's threads. An application's own error, whatever its message says, is not a
   * trap. The recovery listens from construction until it closes, and a closed one hears nothing.
   */
  test("a trap on the worker global fails the instance, until the recovery closes", () => {
    hegel.test((tc) => {
      const listeners = new Map<string, (event: unknown) => void>();
      Reflect.set(
        globalThis,
        "addEventListener",
        (type: string, listener: (event: unknown) => void) => listeners.set(type, listener),
      );
      Reflect.set(
        globalThis,
        "removeEventListener",
        (type: string, listener: (event: unknown) => void) => {
          if (listeners.get(type) === listener) listeners.delete(type);
        },
      );
      try {
        const stderr = tc.draw(gs.sampledFrom(["", "panicked at crates/storage"]));
        const frames: string[] = [];
        const abandoned: string[] = [];
        const worker = withRemote({
          page: {
            frame: (frame) => {
              if (frame.local?.status === "failed") frames.push("failed");
            },
            observed: () => false,
            span: () => undefined,
          },
          pthreads: { close: () => undefined },
          stderr,
        });
        const recovery = new Recovery(worker, (error) => abandoned.push(error.message));
        expect([...listeners.keys()].sort()).toEqual(["error", "unhandledrejection"]);
        const closed = tc.draw(gs.booleans());
        if (closed) {
          recovery.close();
          expect(listeners.size).toBe(0);
        }
        const message = () => tc.draw(gs.sampledFrom([...trapping, ...ordinary]));
        const candidate = (): unknown => {
          switch (
            tc.draw(gs.sampledFrom(["runtime", "named", "error", "string", "other"] as const))
          ) {
            case "runtime":
              return new WebAssembly.RuntimeError(message());
            case "named": {
              // A RuntimeError that crossed from another realm keeps its name, not its class.
              const crossed = new Error(message());
              crossed.name = "RuntimeError";
              return crossed;
            }
            case "error":
              return new Error(message());
            case "string":
              return message();
            default:
              return { message: message() };
          }
        };
        const trap = (value: unknown): string | undefined =>
          value instanceof Error && value.name === "RuntimeError" ? value.message : undefined;
        let trapped: string | undefined;
        if (tc.draw(gs.booleans())) {
          const said = message();
          if (tc.draw(gs.booleans())) {
            // Another realm's uncaught error reaches this global with its message alone.
            listeners.get("error")?.({ error: null, message: said });
            trapped = said;
          } else {
            const error = candidate();
            listeners.get("error")?.({ error, message: said });
            trapped = error === null || error === undefined ? said : trap(error);
          }
        } else {
          const reason = candidate();
          listeners.get("unhandledrejection")?.({ reason });
          trapped = trap(reason);
        }
        if (closed || trapped === undefined) {
          expect(abandoned).toEqual([]);
          expect(frames).toEqual([]);
          return;
        }
        expect(frames).toEqual(["failed"]);
        expect(abandoned).toHaveLength(1);
        expect(abandoned[0]).toContain(`embedded store panicked: ${stderr || trapped}`);
        expect(recovery.state.kind).toBe("closed");
        expect(listeners.size).toBe(0);
      } finally {
        Reflect.deleteProperty(globalThis, "addEventListener");
        Reflect.deleteProperty(globalThis, "removeEventListener");
      }
    }, settings(300));
  });
});

describe("recovery pacing", () => {
  fakeTimers();

  /**
   * Under any drawn run of maintenance jobs, each taking up to most of the idle deadline and some
   * meeting a change: jobs never overlap; a step's budget is the commit's or the job before's
   * answer; a run ends only after an idle wake that answered no step and that no change met; and
   * however long the run, the WAL lane its jobs hold is never told a wedge, since every job that
   * returns is progress.
   */
  test("a maintenance run ends after an idle wake no change met, and progresses with every job", async () => {
    await hegel.testAsync(async (tc) => {
      const jobs: { kind: "step" | "wake"; asked: number; answered: number; changed: boolean }[] =
        [];
      let running = false;
      let recovery: Recovery | undefined;
      const job = (kind: "step" | "wake", asked: number): number => {
        expect(running).toBe(false);
        running = true;
        const last = jobs.length >= 12;
        const answered = last ? 0 : tc.draw(gs.sampledFrom([0, 0, 8, 16]));
        const changed = !last && tc.draw(gs.booleans());
        vi.advanceTimersByTime(
          tc.draw(gs.integers({ minValue: 0, maxValue: RECOVERY_IDLE_MS - RECOVERY_POLL_MS * 2 })),
        );
        if (changed) recovery?.changed(tc.draw(gs.sampledFrom([0, 8])));
        jobs.push({ kind, asked, answered, changed });
        running = false;
        return answered;
      };
      const abandoned: string[] = [];
      const worker = withRemote({
        store: {
          maintenance: {
            step: async (frames: number) => {
              const next = job("step", frames);
              return { frames, remaining: next, next };
            },
            wake: async () => job("wake", 0),
          },
        },
      });
      recovery = new Recovery(worker, (error) => abandoned.push(error.message));
      const commit = tc.draw(gs.sampledFrom([0, 8]));
      recovery.changed(commit);
      for (let turn = 0; turn < 200 && recovery.state.kind !== "idle"; turn += 1)
        await drainMicrotasks();
      await drainMicrotasks();
      expect(abandoned).toEqual([]);
      expect(recovery.state.kind).toBe("idle");
      let budget = commit;
      for (const [at, done] of jobs.entries()) {
        expect(done.kind).toBe(budget === 0 ? "wake" : "step");
        if (done.kind === "step") expect(done.asked).toBe(budget);
        budget = done.answered;
        const more = at + 1 < jobs.length;
        if (done.kind === "wake" && budget === 0) expect(more).toBe(done.changed);
      }
      const final = jobs.at(-1);
      expect(final?.kind).toBe("wake");
      expect(final?.answered).toBe(0);
      expect(final?.changed).toBe(false);
      recovery.close();
    }, settings(200));
  });
});

describe("a failed maintenance run", () => {
  test("ends the run and is recorded, never swallowed", async () => {
    const worker = withRemote({
      store: {
        maintenance: {
          step: async () => {
            throw new Error("step failed");
          },
          wake: async () => {
            throw new Error("wake failed");
          },
        },
      },
    });
    const failed: string[] = [];
    worker.trace.subscribe((span) => {
      if (span.name === "store.maintenance" && span.error !== undefined) failed.push(span.error);
    });
    const recovery = new Recovery(worker, () => undefined);
    recovery.changed(0);
    for (let turn = 0; turn < 20 && recovery.state.kind !== "idle"; turn += 1)
      await drainMicrotasks();
    expect(recovery.state.kind).toBe("idle");
    expect(failed).toEqual(["wake failed"]);
    recovery.close();
  });
});

describe("remoteTickChangesStore", () => {
  const base = emptyRemoteTick();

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
  timer: typeof timer;
} {
  const calls: string[] = [];
  const errors: string[] = [];
  const worker = withRemote({
    page: {
      frame: (frame) => {
        if (frame.local?.status === "failed") calls.push("degraded");
        if (frame.replication?.status === "error") calls.push("reconnect");
      },
      observed: () => false,
      span: () => undefined,
    },
    store: {
      maintenance: {
        step: async () => {
          await (options.checkpoint ?? (async () => void calls.push("wal-write")))();
          return { frames: 0, remaining: 0, next: 0 };
        },
      },
    },
  });
  const recovery = new Recovery(
    worker,
    (error) => {
      calls.push("dead");
      errors.push(error.message);
    },
    options,
  );
  return { calls, errors, recovery, timer };
}

/**
 * A recovery over a store whose maintenance answers from a script: each step the next of
 * `steps` (the first waiting on `hold`, the first `fail` of them failing), each idle wake the
 * next of `wakes`. It records every call to the store's maintenance and every finished
 * `store.checkpoint` span's attributes.
 */
function pacingRecovery(script: {
  steps: { frames: number; remaining: number; next: number }[];
  wakes: number[];
  hold?: Promise<void>;
  fail?: number;
}): { calls: string[]; recovery: Recovery; spans: unknown[] } {
  const calls: string[] = [];
  const spans: unknown[] = [];
  let stepped = 0;
  const worker = withRemote({
    page: {
      frame: () => undefined,
      observed: () => true,
      span: (span) => {
        if (span.name === "store.checkpoint" && span.end !== undefined) spans.push(span.attributes);
      },
    },
    store: {
      maintenance: {
        step: async (frames: number) => {
          calls.push(`step ${frames}`);
          stepped += 1;
          if (stepped === 1) await script.hold;
          if (stepped <= (script.fail ?? 0)) throw new Error("the step failed");
          return script.steps.shift() ?? { frames: 0, remaining: 0, next: 0 };
        },
        wake: async (reason) => {
          calls.push(`wake ${reason}`);
          return script.wakes.shift() ?? 0;
        },
      },
    },
  });
  return { calls, recovery: new Recovery(worker, () => undefined), spans };
}

describe("Recovery", () => {
  fakeTimers();

  test("a commit's step runs as the next store job, then each step it names, with no timer", async () => {
    const { calls, recovery, spans } = pacingRecovery({
      steps: [
        { frames: 64, remaining: 90, next: 32 },
        { frames: 32, remaining: 0, next: 0 },
      ],
      wakes: [0],
    });

    recovery.changed(64);
    await until(() => calls.length === 3);

    expect(calls).toEqual(["step 64", "step 32", "wake idle"]);
    expect(spans).toEqual([
      { frames: 64, remaining: 90 },
      { frames: 32, remaining: 0 },
    ]);
    await drainMicrotasks();
    expect(timer.activeIntervals, "pacing holds no timer once its run ends").toBe(0);
    recovery.close();
  });

  test("a change asking for no step wakes the machine idle, which steps while it asks", async () => {
    const { calls, recovery } = pacingRecovery({
      steps: [{ frames: 128, remaining: 0, next: 0 }],
      wakes: [128, 0],
    });

    recovery.changed();
    await until(() => calls.length === 3);

    expect(calls).toEqual(["wake idle", "step 128", "wake idle"]);
    recovery.close();
  });

  test("changes during a run are taken in by its idle wake, never a second run", async () => {
    const held = Promise.withResolvers<void>();
    const { calls, recovery } = pacingRecovery({
      hold: held.promise,
      steps: [{ frames: 16, remaining: 0, next: 0 }],
      wakes: [0],
    });

    recovery.changed(16);
    await drainMicrotasks();
    recovery.changed(16);
    recovery.changed();
    held.resolve();
    await until(() => calls.length === 2);
    await drainMicrotasks();

    expect(calls).toEqual(["step 16", "wake idle"]);
    recovery.close();
  });

  test("a failed step ends the run, and the next change starts another", async () => {
    const { calls, recovery } = pacingRecovery({
      fail: 1,
      steps: [{ frames: 8, remaining: 0, next: 0 }],
      wakes: [0],
    });

    recovery.changed(8);
    await until(() => calls.length === 1);
    await drainMicrotasks();
    expect(calls).toEqual(["step 8"]);

    recovery.changed(8);
    await until(() => calls.length === 3);
    expect(calls).toEqual(["step 8", "step 8", "wake idle"]);
    recovery.close();
  });

  test("a closed recovery runs no further step", async () => {
    const held = Promise.withResolvers<void>();
    const { calls, recovery } = pacingRecovery({
      hold: held.promise,
      steps: [{ frames: 8, remaining: 4, next: 8 }],
      wakes: [8],
    });

    recovery.changed(8);
    await drainMicrotasks();
    recovery.close();
    recovery.close();
    held.resolve();
    await drainMicrotasks();

    expect(calls).toEqual(["step 8"]);
    expect(timer.activeIntervals).toBe(0);
  });

  test("a store slow on its WAL lane by any amount is waited for, never ended", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("wal-write");
    timer.advance(100 * RECOVERY_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toEqual([]);
    recovery.close();
  });

  test("a thread's crash ends the instance at once, and once", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("wal-write");
    recovery.crashed();
    timer.advance(RECOVERY_IDLE_MS);
    recovery.crashed();
    await drainMicrotasks();

    expect(calls.filter((call) => call === "dead")).toHaveLength(1);
    recovery.close();
  });

  test("a socket silent for exactly the idle interval under a held hosted lane reconnects", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    recovery.arm("pull");
    timer.advance(RECOVERY_IDLE_MS);
    await drainMicrotasks();

    expect(calls).toEqual(["reconnect"]);
    recovery.close();
  });

  test("a lane held turn after turn over a speaking socket is told nothing", async () => {
    const { calls, recovery, timer } = recordingRecovery();

    for (let turn = 0; turn < 6; turn += 1) {
      const disarmTurn = recovery.arm("pull");
      timer.advance(8_000);
      recovery.active();
      disarmTurn();
    }
    await drainMicrotasks();

    expect(calls).toEqual([]);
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
        const ingress = new RecordingIngress();
        const transport = connectTransport(ingress);
        const connecting = transport.connect({ url, convexClientHeader: "convex-embedded-test" });
        await transport.close();
        await expect(connecting).rejects.toThrow(
          expect.objectContaining({ code: "EMBEDDED_REPLICATION" }),
        );
        await expect(ingress.settled(1)).resolves.toEqual([
          { kind: "closed", reason: "client closed" },
        ]);
      });
    });

    test("a superseding connect settles the previous pending connect", async () => {
      await over(async (url) => {
        const transport = connectTransport(new RecordingIngress());
        const first = transport.connect({ url, convexClientHeader: "convex-embedded-test" });
        const second = transport.connect({ url, convexClientHeader: "convex-embedded-test" });
        await expect(first).rejects.toThrow(
          expect.objectContaining({ code: "EMBEDDED_REPLICATION" }),
        );
        second.catch(() => undefined);
        await transport.close();
        await expect(second).rejects.toThrow(
          expect.objectContaining({ code: "EMBEDDED_REPLICATION" }),
        );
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
          remoteIngress: new RecordingIngress(),
          remoteRun: async () => new Promise<void>(() => undefined),
        },
        remote: {
          close: async () => {
            calls.push("close");
          },
          identity: async () => {
            calls.push("identity");
            return { identity: null, contractId: "test" };
          },
          pull: async () => {
            calls.push("pull");
            return emptyRemoteTick();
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

  /**
   * Law: a start that keeps failing is tried again after the base wait doubled for each failure
   * before it, capped, and nothing else decides when: the waits between drawn runs of failed
   * starts are 0.5 s, 1 s, 2 s and so on up to 30 s.
   */
  test("failed starts are retried after waits that double from the base up to the cap", async () => {
    await hegel.testAsync(async (tc) => {
      const failures = tc.draw(gs.integers({ minValue: 2, maxValue: 9 }));
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date", "performance"] });
      try {
        const calls: string[] = [];
        const starts: number[] = [];
        const refused = Promise.reject(new Error("network unavailable"));
        refused.catch(() => undefined);
        const state = remoteStartState(calls, refused);
        const start = state.store.remote?.start;
        if (state.store.remote !== undefined && start !== undefined)
          state.store.remote.start = async (...args) => {
            starts.push(Date.now());
            return await start(...args);
          };
        const remote: WorkerRemote = state.remote;
        await remote.ensure(remoteOptions, () => undefined);
        while (starts.length < failures) await vi.advanceTimersToNextTimerAsync();
        const waits = starts.slice(1).map((at, index) => at - (starts[index] ?? at));
        expect(waits).toEqual(waits.map((_, index) => Math.min(30_000, 500 * 2 ** index)));
        await remote.close();
      } finally {
        vi.useRealTimers();
      }
    }, settings(10));
  });

  test("a start that fails after the network came back is tried again at once", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date", "performance"] });
    try {
      const calls: string[] = [];
      const gate = Promise.withResolvers<void>();
      gate.promise.catch(() => undefined);
      const state = remoteStartState(calls, gate.promise);
      const remote: WorkerRemote = state.remote;
      const ready = remote.ensure(remoteOptions, () => undefined);
      remote.network.write(false);
      remote.network.write(true);
      gate.reject(new Error("network unavailable"));
      await ready;
      const before = calls.filter((call) => call === "start").length;
      await vi.advanceTimersByTimeAsync(0);
      expect(calls.filter((call) => call === "start").length).toBe(before + 1);
      await remote.close();
    } finally {
      vi.useRealTimers();
    }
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
    runtime.recovery?.crashed();
    return { leader, ran, runtime };
  }

  test("publishes a failed local frame before asking the page to dispose", async () => {
    const order: string[] = [];
    const runtime = recoveryWorker({});
    const leader = recoveryLeader(runtime, () => order.push("page-dispose"));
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
    });

    runtime.recovery?.crashed();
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
      expect(result?.error?.message).toBe("embedded store thread crashed");
      expect(ran).not.toContain(kind);
      await leader.close();
    },
  );
});

async function drainMicrotasks(): Promise<void> {
  for (let index = 0; index < 5; index += 1) await Promise.resolve();
}
