import { afterEach, describe, expect, test, vi } from "vitest";

import { EmbeddedError, StoreEndedError } from "../../src/lib/error";
import { Ids } from "../../src/runtime/doc";
import { Pump, Scheduler, type SchedulerHost } from "../../src/runtime/scheduler";
import type { RuntimeCalls } from "../../src/runtime/service";
import { Trace } from "../../src/runtime/trace";
import { forged } from "../testkit/value";
import type { ScheduledFunctionKind } from "../../src/storage/types";

function fakeHost(remoteEnabled: boolean): SchedulerHost {
  return {
    ids: new Ids(),
    store: {
      clock: { read: () => 1 },
      schedule: { write: async () => undefined, cancel: async () => undefined },
    },
    remoteEnabled,
    trace: new Trace("test"),
    now: () => 1,
  };
}

function fakeCalls(kind: ScheduledFunctionKind): RuntimeCalls {
  return {
    kind: async () => kind,
    mutation: async () => undefined,
    query: async () => undefined,
  };
}

describe("local-only scheduled actions", () => {
  test("scheduling an action without a remote action runtime is unsupported", async () => {
    const scheduler = new Scheduler(fakeHost(false), fakeCalls("action"));
    let thrown: unknown;
    await scheduler.runAfter(0, "jobs:doWork").catch((error) => {
      thrown = error;
    });
    expect(thrown).toBeInstanceOf(EmbeddedError);
    expect(thrown).toHaveProperty("code", "EMBEDDED_UNSUPPORTED");
  });

  test("scheduling a mutation is always allowed", async () => {
    const scheduler = new Scheduler(fakeHost(false), fakeCalls("mutation"));
    expect(typeof (await scheduler.runAfter(0, "jobs:tidy"))).toBe("string");
  });

  test("a remote action runtime permits scheduled actions", async () => {
    const scheduler = new Scheduler(fakeHost(true), fakeCalls("action"));
    expect(typeof (await scheduler.runAfter(0, "jobs:doWork"))).toBe("string");
  });
});

describe("the schedule pump", () => {
  afterEach(() => vi.unstubAllGlobals());

  test("arms its timer under a browser setTimeout, which returns a number", () => {
    const nodeSetTimeout = setTimeout;
    const armed: number[] = [];
    vi.stubGlobal("setTimeout", (run: () => void, delay: number) => {
      const id = Number(nodeSetTimeout(run, delay));
      armed.push(id);
      return id;
    });
    const pump = new Pump(
      forged({ now: () => 1, store: { schedule: { wake: { read: async () => undefined } } } }),
      fakeCalls("mutation"),
    );
    try {
      pump.wake(60_000);
    } finally {
      pump.stop();
    }
    expect(armed).toHaveLength(1);
  });
});

describe("a failed schedule read", () => {
  afterEach(() => vi.useRealTimers());

  /**
   * A schedule read that fails is recorded and waits for the pump's next wake, never a timer: a
   * store that ended stops the pump, and any other failure drains again only when woken.
   */
  test.each([
    ["the store ended", new StoreEndedError("ended"), "stopped"],
    ["a read failed", new EmbeddedError("EMBEDDED_STORAGE", "read failed"), "idle"],
  ] as const)("when %s, it arms no retry", async (_name, failure, state) => {
    vi.useFakeTimers();
    let reads = 0;
    const trace = new Trace("test");
    const errors: string[] = [];
    trace.subscribe((span) => {
      if (span.error !== undefined) errors.push(span.error);
    });
    const pump = new Pump(
      forged({
        now: () => 1,
        trace,
        store: {
          schedule: {
            lease: { write: async () => undefined },
            wake: {
              read: async () => {
                reads += 1;
                throw failure;
              },
            },
          },
        },
      }),
      fakeCalls("mutation"),
    );
    try {
      pump.wake();
      await vi.advanceTimersByTimeAsync(0);
      expect(reads).toBe(1);
      expect(errors).toEqual([failure.message]);
      expect(pump.state).toBe(state);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(reads).toBe(1);
      pump.wake();
      await vi.advanceTimersByTimeAsync(0);
      expect(reads).toBe(state === "stopped" ? 1 : 2);
    } finally {
      pump.stop();
    }
  });
});
