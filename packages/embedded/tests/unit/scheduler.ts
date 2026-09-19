import { describe, expect, test } from "vitest";

import { isEmbeddedError } from "../../src/lib/error";
import { createSchedulerService } from "../../src/runtime/scheduler";
import type { RuntimeCalls } from "../../src/runtime/service";
import type { ScheduledFunctionKind } from "../../src/storage/types";

function fakeHost(remoteEnabled: boolean): Parameters<typeof createSchedulerService>[0] {
  return {
    store: {
      clock: { read: () => 1 },
      schedule: { write: async () => undefined, cancel: async () => undefined },
    },
    remoteEnabled,
    emit: () => undefined,
  };
}

function fakeCalls(kind: ScheduledFunctionKind): RuntimeCalls {
  return {
    kind: async () => kind,
    runMutation: async () => undefined,
    runQuery: async () => undefined,
    runAction: async () => undefined,
  };
}

describe("local-only scheduled actions", () => {
  test("scheduling an action without a remote action runtime is unsupported", async () => {
    const scheduler = createSchedulerService(fakeHost(false), fakeCalls("action"));
    let thrown: unknown;
    await scheduler.runAfter(0, "jobs:doWork").catch((error) => {
      thrown = error;
    });
    expect(isEmbeddedError(thrown, "EMBEDDED_UNSUPPORTED")).toBe(true);
  });

  test("scheduling a mutation is always allowed", async () => {
    const scheduler = createSchedulerService(fakeHost(false), fakeCalls("mutation"));
    expect(typeof (await scheduler.runAfter(0, "jobs:tidy"))).toBe("string");
  });

  test("a remote action runtime permits scheduled actions", async () => {
    const scheduler = createSchedulerService(fakeHost(true), fakeCalls("action"));
    expect(typeof (await scheduler.runAfter(0, "jobs:doWork"))).toBe("string");
  });
});
