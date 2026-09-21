import { describe, expect, test, vi } from "vitest";

import { DevtoolsSource, type DevtoolsRuntime } from "../../src/devtools/core/source";
import { runtimeFailureRecovery } from "../../src/devtools/core/runtime-failure";
import { IDLE_CONNECTION } from "../../src/devtools/core/types";
import { time } from "../../src/devtools/ui/dom";
import { deferred } from "../../src/lib/promise";
import type { EmbeddedConnectionState } from "../../src/runtime/client";
import type { RunnerDevtoolsSnapshot } from "../../src/runtime/runner";
import { Trace, type Span } from "../../src/runtime/trace";

const emptyRuntime = () => ({
  merge: [],
  data: [],
  functions: [],
  runtime: { role: "leader", tableCount: 0 },
  scheduler: { jobs: [] },
  schema: [],
  storage: { dirtyHeads: [], files: [], idMappings: [], projections: [], uploads: [] },
});

function client() {
  const listeners = new Set<(state: EmbeddedConnectionState) => void>();
  let state = IDLE_CONNECTION;
  return {
    trace: new Trace("test"),
    connection: {
      get: () => state,
      subscribe(listener: (state: EmbeddedConnectionState) => void) {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
      write(next: EmbeddedConnectionState) {
        state = next;
        for (const listener of listeners) listener(next);
      },
    },
  };
}

function runtime(
  snapshot: () => Promise<RunnerDevtoolsSnapshot>,
  overrides: Partial<DevtoolsRuntime> & {
    counts?: (tables: string[]) => Promise<Record<string, number>>;
  } = {},
) {
  return {
    resettable: false,
    resetLocalStore: async () => undefined,
    run: async () => undefined,
    rows: async (table: string) => ({ cursor: null, isDone: true, rows: [], table }),
    patch: async () => undefined,
    remove: async () => undefined,
    clear: async () => undefined,
    ...overrides,
    snapshot: vi.fn(snapshot),
    counts: vi.fn(overrides.counts ?? (async () => ({}))),
  };
}

function commit(tables: readonly string[], seq: number): Span {
  return {
    id: `store:${seq}`,
    name: "store.commit",
    start: seq,
    end: seq,
    attributes: { source: "remote", commit_seq: seq, tables, writes: 1, deletes: 0 },
    events: [],
  };
}

const waitForInvalidation = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

test("formats span time as a UTC clock reading", () => {
  expect(time(65_432)).toBe("00:01:05.432");
  expect(time(undefined)).toBe("");
});

describe("devtools runtime recovery", () => {
  test("classifies stale storage artifacts separately from recoverable local data", () => {
    const artifact = runtimeFailureRecovery(
      "storage artifact binding contract mismatch at wasm: expected current, got stale",
    );
    expect(artifact).toMatchObject({ kind: "artifact-contract", retry: false, reset: false });
    expect(artifact.summary).toContain("Rebuild or reinstall the browser WASM storage artifact");
    expect(artifact.summary).toContain("reload");

    expect(runtimeFailureRecovery("incompatible store: physical layout changed")).toMatchObject({
      kind: "local-data",
      retry: true,
      reset: true,
    });
    for (const message of [
      "turso: Corrupt database page",
      "turso: I/O error: short read on page 1: expected 512 bytes, got 1",
    ]) {
      expect(runtimeFailureRecovery(message)).toMatchObject({
        kind: "local-data",
        retry: true,
        reset: true,
      });
    }
  });

  test("does not offer a local-store reset for an artifact contract mismatch", async () => {
    const resetLocalStore = vi.fn(async () => undefined);
    const source = new DevtoolsSource(
      client(),
      runtime(
        async () => {
          throw new Error(
            "storage artifact binding contract mismatch at wasm: expected new, got old",
          );
        },
        { resettable: true, resetLocalStore },
      ),
    );
    try {
      await source.refresh();
      expect(source.getSnapshot("data").runtime.status).toBe("error");
      expect(source.canResetFailedLocalStore()).toBe(false);
      await expect(source.resetFailedLocalStore()).rejects.toThrow(
        "only after a recoverable local-store failure",
      );
      expect(resetLocalStore).not.toHaveBeenCalled();
    } finally {
      source.dispose();
    }
  });
});

describe("the devtools source as a window into the trace", () => {
  test("retains a span once, replacing the open copy when it closes", async () => {
    const fake = client();
    const source = new DevtoolsSource(
      fake,
      runtime(async () => emptyRuntime()),
    );
    let invalidations = 0;
    const stop = source.subscribe("activity", () => invalidations++);
    try {
      await waitForInvalidation();
      invalidations = 0;
      const live = fake.trace.open("client.mutation", { function: "documents:write" });
      const child = fake.trace.open("runner.mutation", { handler_ms: 3 }, live.id);
      fake.trace.close(child);
      expect(source.getSnapshot("activity").activity.map((span) => span.end)).toEqual([
        undefined,
        expect.any(Number),
      ]);
      fake.trace.close(live, new Error("rejected"));
      await waitForInvalidation();

      const activity = source.getSnapshot("activity").activity;
      expect(activity).toHaveLength(2);
      expect(activity[1]).toMatchObject({ name: "client.mutation", error: "rejected" });
      expect(invalidations).toBe(1);
      expect(source.getSnapshot("replication").performance.buckets[0]?.mutationErrors).toBe(1);

      source.clear();
      expect(source.getSnapshot("activity").activity).toEqual([]);
    } finally {
      stop();
      source.dispose();
    }
  });

  test("keeps the replication view stable across spans and follows the connection cell", async () => {
    const fake = client();
    const source = new DevtoolsSource(
      fake,
      runtime(async () => emptyRuntime()),
    );
    await source.refresh();
    let replicationInvalidations = 0;
    const stop = source.subscribe("replication", () => replicationInvalidations++);
    await waitForInvalidation();
    replicationInvalidations = 0;
    try {
      const first = source.getSnapshot("replication");
      expect(source.getSnapshot("replication")).toBe(first);
      fake.trace.close(fake.trace.open("client.query", { function: "documents:list" }));
      await waitForInvalidation();
      expect(replicationInvalidations).toBe(0);

      const tick = fake.trace.open("remote.tick", { attempt: 1, wake_count: 2 });
      tick.set({ "push.accepted": 1 });
      fake.trace.close(tick);
      await waitForInvalidation();
      expect(replicationInvalidations).toBe(1);
      const replication = source.getSnapshot("replication");
      expect(replication.replication.latest?.span.attributes).toMatchObject({
        "push.accepted": 1,
        wake_count: 2,
      });
      expect(replication.performance.buckets[0]).toMatchObject({ ticks: 1, wakeRequests: 2 });

      const online: EmbeddedConnectionState = {
        local: { status: "ready", persistence: "durable" },
        replication: { status: "online", sync: "idle" },
      };
      fake.connection.write(online);
      await waitForInvalidation();
      expect(replicationInvalidations).toBe(2);
      expect(source.getSnapshot("replication").connection).toBe(online);
    } finally {
      stop();
      source.dispose();
    }
  });

  test("coalesces concurrent forced refreshes into one trailing snapshot", async () => {
    const first = deferred<ReturnType<typeof emptyRuntime>>();
    let calls = 0;
    const bridge = runtime(async () => {
      calls += 1;
      return calls === 1 ? first.promise : emptyRuntime();
    });
    const source = new DevtoolsSource(client(), bridge);
    const refreshes = [source.refresh(), source.refresh(), source.refresh()];
    const callsBeforeRelease = bridge.snapshot.mock.calls.length;
    first.resolve(emptyRuntime());
    await Promise.all(refreshes);
    source.dispose();

    expect(callsBeforeRelease).toBe(1);
    expect(bridge.snapshot).toHaveBeenCalledTimes(2);
  });

  test("a store commit refreshes only the application tables it names", async () => {
    vi.useFakeTimers();
    const fake = client();
    const runtimeSnapshot = {
      ...emptyRuntime(),
      data: [{ name: "documents", rowCount: 0, system: false }],
    };
    const bridge = runtime(async () => runtimeSnapshot, { counts: async () => ({ documents: 1 }) });
    const source = new DevtoolsSource(fake, bridge);
    let invalidations = 0;
    const stop = source.subscribe("data", () => invalidations++);
    try {
      await vi.runAllTimersAsync();
      bridge.counts.mockClear();
      invalidations = 0;
      fake.trace.publish(commit(["documents"], 1));
      await vi.runAllTimersAsync();
      expect(bridge.counts).toHaveBeenCalledOnce();
      expect(bridge.counts).toHaveBeenCalledWith(["documents"]);
      expect(source.getSnapshot("data").data).toEqual([
        { name: "documents", rowCount: 1, system: false },
      ]);
      expect(invalidations).toBe(1);

      bridge.counts.mockClear();
      bridge.snapshot.mockClear();
      invalidations = 0;
      fake.trace.publish(commit(["_id_mappings"], 2));
      await vi.runAllTimersAsync();
      expect(bridge.counts).not.toHaveBeenCalled();
      expect(bridge.snapshot).not.toHaveBeenCalled();
      expect(invalidations).toBe(0);
    } finally {
      stop();
      source.dispose();
      vi.useRealTimers();
    }
  });

  test("system tables refetch the runtime snapshot for the storage and scheduler tabs", async () => {
    vi.useFakeTimers();
    const fake = client();
    const bridge = runtime(async () => emptyRuntime());
    const source = new DevtoolsSource(fake, bridge);
    const storage = vi.fn();
    const scheduler = vi.fn();
    const stops = [source.subscribe("storage", storage), source.subscribe("scheduler", scheduler)];
    try {
      await vi.runAllTimersAsync();
      bridge.snapshot.mockClear();
      storage.mockClear();
      scheduler.mockClear();
      fake.trace.publish(commit(["_storage"], 1));
      await vi.runAllTimersAsync();
      expect(bridge.snapshot).toHaveBeenCalled();
      expect(storage).toHaveBeenCalled();
      expect(scheduler.mock.calls.length).toBeGreaterThan(0);

      bridge.snapshot.mockClear();
      fake.trace.publish(commit(["_scheduled_jobs"], 2));
      await vi.runAllTimersAsync();
      expect(bridge.snapshot).toHaveBeenCalledTimes(1);
    } finally {
      for (const stop of stops) stop();
      source.dispose();
      vi.useRealTimers();
    }
  });

  test("bounds continuous data count refreshes to one in flight and one trailing read", async () => {
    vi.useFakeTimers();
    const fake = client();
    const firstCounts = deferred<Record<string, number>>();
    let countReads = 0;
    const bridge = runtime(async () => emptyRuntime(), {
      counts: async () => {
        countReads += 1;
        return countReads === 1 ? firstCounts.promise : { documents: 2 };
      },
    });
    const source = new DevtoolsSource(fake, bridge);
    const stop = source.subscribe("data", () => undefined);
    try {
      await vi.runAllTimersAsync();
      bridge.counts.mockClear();
      fake.trace.publish(commit(["documents"], 1));
      await vi.advanceTimersByTimeAsync(100);
      for (let seq = 2; seq < 22; seq += 1) fake.trace.publish(commit(["documents"], seq));
      await vi.advanceTimersByTimeAsync(1_000);
      expect(bridge.counts).toHaveBeenCalledTimes(1);

      firstCounts.resolve({ documents: 1 });
      await vi.runAllTimersAsync();
      expect(bridge.counts).toHaveBeenCalledTimes(2);
    } finally {
      firstCounts.resolve({ documents: 1 });
      stop();
      source.dispose();
      vi.useRealTimers();
    }
  });

  test("spans published before the panel subscribes are still listed", async () => {
    const fake = client();
    const source = new DevtoolsSource(
      fake,
      runtime(async () => emptyRuntime()),
    );
    fake.trace.close(fake.trace.open("client.query", { function: "documents:list" }));
    const stop = source.subscribe("activity", () => undefined);
    try {
      expect(source.getSnapshot("activity").activity.map((span) => span.name)).toEqual([
        "client.query",
      ]);
      source.dispose();
      fake.trace.close(fake.trace.open("client.query", { function: "documents:list" }));
      expect(source.getSnapshot("activity").activity).toHaveLength(1);
    } finally {
      stop();
    }
  });
});
