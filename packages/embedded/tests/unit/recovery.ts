import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";

import { emptyRemoteTick } from "../testkit/fake/remote";
import { until, withRemote, workerPage } from "../testkit/runtime";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import {
  RECOVERY_CALL_MS,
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

type Lane = "pull" | "remote-start" | "wal-write";

/**
 * What the poll at `now` tells, as the watchdog's laws say, moving each lane a call holds as
 * progressing: the first lane in order that is wedged, a reconnect when it is not the WAL lane and
 * the transport is silent for the idle deadline, else a dead instance; `undefined` when none is.
 */
function poll(
  now: number,
  held: ReadonlyMap<Lane, { since: number }>,
  open: ReadonlyMap<number, number>,
  transport: number,
): string[] | undefined {
  const due = open.size === 0 ? undefined : Math.min(...open.values());
  const waiting = due !== undefined && now < due;
  const silent = now - transport >= RECOVERY_IDLE_MS;
  for (const name of ["pull", "remote-start", "wal-write"] as const) {
    const kept = held.get(name);
    if (kept === undefined) continue;
    if (name !== "wal-write" && waiting) {
      if (silent) return ["reconnect"];
      kept.since = now;
      continue;
    }
    if (now - kept.since >= RECOVERY_IDLE_MS)
      return name !== "wal-write" && silent ? ["reconnect"] : ["degraded", "dead"];
  }
  return undefined;
}

describe("recovery lanes", () => {
  fakeTimers();

  /**
   * Under any drawn arms, disarms, progress, frames sent and received, dropped sockets and seconds
   * passing: no wedge is told while every held lane made progress (or was armed) within the idle
   * deadline, a lane silent for it is told at the poll that finds it — the first of the lanes in
   * order — as a reconnect when it is not the WAL lane and the transport was silent as long, else
   * as a dead instance; and once no lane is held the poller stops. A hosted call in flight, until
   * its own deadline, holds every lane but the WAL lane as progressing, unless the transport went
   * silent for the idle deadline, which reconnects; a response ends the call and a dropped socket
   * every call. Every frame either way is transport activity. Arming a held lane keeps its older
   * deadline, and only its own disarm drops it: an earlier hold's disarm drops nothing.
   */
  test("a lane is told a wedge exactly when it has been silent for the idle deadline", () => {
    const lanes = ["pull", "remote-start", "wal-write"] as const;
    hegel.test((tc) => {
      vi.useFakeTimers({
        toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "performance"],
      });
      try {
        // A call's deadline drawn shorter than the idle deadline, so calls end while lanes wait.
        const callMs = tc.draw(gs.sampledFrom([3_000, 7_000, RECOVERY_CALL_MS]));
        const { calls, recovery, timer } = recordingRecovery({ callMs });
        const seconds = RECOVERY_IDLE_MS / 1_000;
        let now = 0;
        let transport = 0;
        const held = new Map<Lane, { since: number; disarm: () => void }>();
        const stale = new Map<Lane, (() => void)[]>();
        const open = new Map<number, number>();
        let requests = 0;
        const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
        for (let step = 0; step < steps; step += 1) {
          const lane = tc.draw(gs.sampledFrom(lanes));
          const kinds = ["arm", "disarm", "progress", "send", "receive", "drop", "wait"] as const;
          switch (tc.draw(gs.sampledFrom(kinds))) {
            case "arm": {
              const disarm = recovery.arm(lane);
              if (!held.has(lane)) held.set(lane, { since: now, disarm });
              break;
            }
            case "disarm": {
              const kept = held.get(lane);
              const earlier = stale.get(lane) ?? [];
              if (earlier.length > 0 && tc.draw(gs.booleans())) {
                tc.draw(gs.sampledFrom(earlier))();
                break;
              }
              kept?.disarm();
              if (kept !== undefined) stale.set(lane, [...earlier, kept.disarm]);
              held.delete(lane);
              if (held.size === 0) {
                expect(timer.activeIntervals).toBe(0);
                expect(recovery.state.kind).toBe("idle");
              }
              break;
            }
            case "send":
              if (tc.draw(gs.booleans())) {
                requests += 1;
                recovery.sent(`{"type":"Mutation","requestId":${requests},"udfPath":"a:b"}`);
                open.set(requests, now + callMs);
              } else recovery.sent('{"type":"Connect"}');
              transport = now;
              break;
            case "receive": {
              const id = tc.draw(gs.sampledFrom([0, ...open.keys()]));
              recovery.received(`{"type":"MutationResponse","requestId":${id},"success":true}`);
              open.delete(id);
              transport = now;
              break;
            }
            case "drop":
              recovery.dropped();
              open.clear();
              break;
            case "progress": {
              recovery.progress(lane);
              transport = now;
              const kept = held.get(lane);
              if (kept !== undefined) kept.since = now;
              break;
            }
            case "wait":
              for (
                let left = tc.draw(gs.integers({ minValue: 1, maxValue: seconds + 4 }));
                left > 0;
                left -= 1
              ) {
                timer.advance(1_000);
                now += 1_000;
                const told = poll(now, held, open, transport);
                expect(calls).toEqual(told ?? []);
                if (told !== undefined) return;
              }
          }
          expect(recovery.state.kind).toBe(held.size > 0 ? "armed" : "idle");
          expect(timer.activeIntervals).toBe(held.size > 0 ? 1 : 0);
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
   * A WebAssembly trap reaching the worker global, as an `error` event's error or message or an
   * unhandled rejection's reason, fails the instance at once with the panic the artifact wrote to
   * stderr, else the trap's own message: an `Error` traps when it is a `WebAssembly.RuntimeError`
   * or its message names a trap, a string when it names one, and nothing else does. The recovery
   * listens from construction until it closes, and a closed one hears nothing.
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
          switch (tc.draw(gs.sampledFrom(["runtime", "error", "string", "other"] as const))) {
            case "runtime":
              return new WebAssembly.RuntimeError(message());
            case "error":
              return new Error(message());
            case "string":
              return message();
            default:
              return { message: message() };
          }
        };
        const trap = (value: unknown): string | undefined => {
          if (value instanceof WebAssembly.RuntimeError) return value.message;
          const text =
            value instanceof Error ? value.message : typeof value === "string" ? value : undefined;
          return text !== undefined && trapping.includes(text) ? text : undefined;
        };
        let trapped: string | undefined;
        if (tc.draw(gs.booleans())) {
          const error = candidate();
          const said = candidate();
          listeners.get("error")?.({ error, message: said });
          trapped = trap(error) ?? trap(said);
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

describe("a lane waiting on a call", () => {
  fakeTimers();

  /**
   * A lane held while one hosted call is in flight is told nothing before the call's deadline
   * unless the transport goes silent for the idle deadline, which reconnects at that poll; from
   * the deadline on it is judged from the last poll the call held it at. Drawn: the call's
   * deadline and when the transport speaks, so both boundaries fall on a poll.
   */
  test("is held until its call's deadline, unless the transport falls silent first", () => {
    hegel.test((tc) => {
      vi.useFakeTimers({
        toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "performance"],
      });
      try {
        const seconds = tc.draw(gs.integers({ minValue: 1, maxValue: 40 }));
        const callMs = seconds * 1_000;
        const { calls, recovery, timer } = recordingRecovery({ callMs });
        const lane = tc.draw(gs.sampledFrom(["pull", "remote-start"] as const));
        const held = new Map<Lane, { since: number }>([[lane, { since: 0 }]]);
        recovery.arm(lane);
        recovery.sent('{"type":"Mutation","requestId":1,"udfPath":"a:b"}');
        const open = new Map([[1, callMs]]);
        const spoken = new Set(
          tc.draw(gs.arrays(gs.integers({ minValue: 1, maxValue: 60 }), { maxSize: 4 })),
        );
        let transport = 0;
        for (let now = 1_000; now <= 90_000; now += 1_000) {
          timer.advance(1_000);
          const told = poll(now, held, open, transport);
          expect(calls).toEqual(told ?? []);
          if (told !== undefined) return;
          if (spoken.has(now / 1_000)) {
            recovery.active();
            transport = now;
          }
        }
        expect.unreachable("a held lane is told by the time its call and idle deadline pass");
      } finally {
        vi.useRealTimers();
      }
    }, settings(300));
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

/**
 * One step of the actor's pull turn as the watchdog sees it: a hosted call answered after a drawn
 * wait over a socket that keeps speaking (a mutation, or a one-shot query the actor removes once
 * answered), local work that reports progress within the idle deadline, a local job that never
 * returns, a call the actor keeps past its own deadline, or a call on a socket gone silent.
 */
type Step =
  | { kind: "mutation" | "query"; ms: number }
  | { kind: "work"; ms: number }
  | { kind: "hang" }
  | { kind: "stuck" }
  | { kind: "silent" };

describe("the pull lane's watchdog", () => {
  fakeTimers();

  /**
   * Law: the watchdog judges only local progress. Over drawn turns of hosted calls (each answered
   * within the actor's deadline for it, however long past the idle deadline), local work and the
   * replica's inbox subscription, the store is judged exactly when the actor made no local
   * progress for the idle deadline with no call in flight, kept a call past its own deadline, or
   * waited on a socket silent for the idle deadline.
   */
  test("a hosted call in flight is transport; only a silent local job or an overdue call is judged", () => {
    hegel.test((tc) => {
      const { calls, recovery, timer } = recordingRecovery();
      const disarm = recovery.arm("pull");
      recovery.sent(
        '{"type":"ModifyQuerySet","baseVersion":0,"newVersion":1,"modifications":[{"type":"Add","queryId":0,"udfPath":"embedded:pull","args":[{"request":{"epoch":0,"kind":"inbox","replicaId":"r"}}]}]}',
      );
      const steps = tc.draw(
        gs.arrays(
          gs.oneOf<Step>(
            gs
              .tuples(
                gs.sampledFrom(["mutation", "query"] as const),
                gs.integers({ minValue: 1, maxValue: RECOVERY_CALL_MS / RECOVERY_POLL_MS - 2 }),
              )
              .map(([kind, polls]): Step => ({ kind, ms: polls * RECOVERY_POLL_MS })),
            gs
              .integers({ minValue: 0, maxValue: RECOVERY_IDLE_MS / RECOVERY_POLL_MS - 2 })
              .map((polls): Step => ({ kind: "work", ms: polls * RECOVERY_POLL_MS })),
            gs.just<Step>({ kind: "hang" }),
            gs.just<Step>({ kind: "stuck" }),
            gs.just<Step>({ kind: "silent" }),
          ),
          { minSize: 1, maxSize: 8 },
        ),
      );
      /** Waits `ms` on a socket that speaks well within every idle deadline. */
      const speaking = (ms: number) => {
        for (let left = ms; left > 0; left -= RECOVERY_IDLE_MS / 4) {
          timer.advance(Math.min(left, RECOVERY_IDLE_MS / 4));
          recovery.received('{"type":"Ping"}');
        }
      };
      let id = 0;
      let judged = false;
      for (const step of steps) {
        id += 1;
        if (step.kind === "hang") {
          timer.advance(RECOVERY_IDLE_MS + 2 * RECOVERY_POLL_MS);
          judged = true;
          break;
        }
        if (step.kind === "silent") {
          recovery.sent(
            `{"type":"Mutation","requestId":${id},"udfPath":"embedded:page","args":[{}]}`,
          );
          timer.advance(RECOVERY_IDLE_MS + 2 * RECOVERY_POLL_MS);
          judged = true;
          break;
        }
        if (step.kind === "stuck") {
          recovery.sent(
            `{"type":"Mutation","requestId":${id},"udfPath":"embedded:page","args":[{}]}`,
          );
          timer.advance(RECOVERY_CALL_MS + RECOVERY_IDLE_MS + 2 * RECOVERY_POLL_MS);
          judged = true;
          break;
        }
        if (step.kind === "work") timer.advance(step.ms);
        else if (step.kind === "mutation") {
          recovery.sent(
            `{"type":"Mutation","requestId":${id},"udfPath":"embedded:page","args":[{}]}`,
          );
          speaking(step.ms);
          recovery.received(
            `{"logLines":[],"requestId":${id},"result":null,"success":true,"ts":"AAAA","type":"MutationResponse"}`,
          );
        } else {
          recovery.sent(
            `{"type":"ModifyQuerySet","baseVersion":${id},"newVersion":${id + 1},"modifications":[{"type":"Add","queryId":${id},"udfPath":"embedded:pull","args":[{"request":{"kind":"open"}}]}]}`,
          );
          speaking(step.ms);
          recovery.sent(
            `{"type":"ModifyQuerySet","baseVersion":${id + 1},"newVersion":${id + 2},"modifications":[{"type":"Remove","queryId":${id}}]}`,
          );
        }
        expect(calls, JSON.stringify(steps)).toEqual([]);
        recovery.progress("pull");
      }
      expect(calls.length > 0, JSON.stringify(steps)).toBe(judged);
      disarm();
      recovery.close();
    }, settings(200));
  });
});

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
    const { calls, recovery, timer } = recordingRecovery();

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
    const { calls, recovery, timer } = recordingRecovery();

    for (let turn = 0; turn < 6; turn += 1) {
      const disarmTurn = recovery.arm("pull");
      timer.advance(8_000);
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
      expect(result?.error?.message).toBe("embedded store instance wedged on wal-write lane");
      expect(ran).not.toContain(kind);
      await leader.close();
    },
  );
});

async function drainMicrotasks(): Promise<void> {
  for (let index = 0; index < 5; index += 1) await Promise.resolve();
}
