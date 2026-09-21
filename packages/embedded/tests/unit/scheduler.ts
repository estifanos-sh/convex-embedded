import { afterEach, describe, expect, test, vi } from "vitest";

import { EmbeddedError } from "../../src/lib/error";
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
    action: async () => undefined,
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
