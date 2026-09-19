import { describe, expect, test, vi } from "vitest";

import { createEmbeddedDevtoolsSource } from "../../src/devtools/core/source";
import { runtimeFailureRecovery } from "../../src/devtools/core/runtime-failure";
import { time } from "../../src/devtools/ui/dom";
import { deferred } from "../../src/lib/promise";
import { createDevtoolsBridge, type DevtoolsClientSnapshot } from "../../src/runtime/bridge";
import type { EmbeddedClient } from "../../src/runtime/client";
import type { DiagnosticEvent } from "../../src/runtime/events";

const emptyClient = (): DevtoolsClientSnapshot => ({
  closed: false,
  operations: [],
  queries: [],
  runnerId: "runner",
  uploads: [],
});

const emptyRuntime = () => ({
  merge: [],
  data: [],
  functions: [],
  runtime: { role: "leader", tableCount: 0 },
  scheduler: { jobs: [] },
  schema: [],
  storage: { dirtyHeads: [], files: [], idMappings: [], projections: [], uploads: [] },
});

const waitForInvalidation = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

test("formats monotonic event time without treating it as Unix epoch time", () => {
  expect(time(65_432)).toBe("T+1:05.432");
  expect(time(undefined)).toBe("");
});

describe("devtools runtime recovery", () => {
  test("classifies stale storage artifacts separately from recoverable local data", () => {
    const artifact = runtimeFailureRecovery(
      "storage artifact binding contract mismatch at wasm: expected current, got stale",
    );
    expect(artifact).toMatchObject({
      kind: "artifact-contract",
      retry: false,
      reset: false,
    });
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
    const client = {} as EmbeddedClient;
    const resetLocalStore = vi.fn(async () => undefined);
    createDevtoolsBridge(client, {
      canResetLocalStore: () => true,
      clearActivity: () => undefined,
      resetLocalStore,
      runFunction: async () => undefined,
      runtime: async () => {
        throw new Error(
          "storage artifact binding contract mismatch at wasm: expected new, got old",
        );
      },
      snapshot: emptyClient,
    });
    const source = createEmbeddedDevtoolsSource(client);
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

describe("devtools snapshot serialization", () => {
  test("exposes stable performance snapshots without operation replication invalidations", async () => {
    const client = {} as EmbeddedClient;
    const bridge = createDevtoolsBridge(client, {
      canResetLocalStore: () => false,
      clearActivity: () => undefined,
      resetLocalStore: async () => undefined,
      runFunction: async () => undefined,
      runtime: async () => emptyRuntime(),
      snapshot: emptyClient,
    });
    const source = createEmbeddedDevtoolsSource(client);
    await source.refresh();
    let replicationInvalidations = 0;
    const stop = source.subscribe("replication", () => {
      replicationInvalidations++;
    });
    await waitForInvalidation();
    replicationInvalidations = 0;
    try {
      const first = source.getSnapshot("replication");
      expect(source.getSnapshot("replication")).toBe(first);
      bridge.emit({
        at: 1,
        id: 1,
        kind: "mutation",
        name: "write",
        phase: "finish",
        status: "success",
        timing: {
          argsEncodeMs: 0,
          batchMs: 0,
          beginMs: 0,
          commitMs: 0,
          handlerMs: 0,
          mutationId: true,
          notifyMs: 0,
          prepareMs: 0,
          resultEncodeMs: 0,
          totalMs: 12,
        },
        type: "operation",
      });
      expect(source.getSnapshot("replication").performance.buckets[0]?.mutationDurationMaxMs).toBe(
        12,
      );
      expect(replicationInvalidations).toBe(0);
      bridge.emit({
        at: 2,
        attempt: 1,
        localProgressWakeCount: 1,
        status: "idle",
        type: "remote",
        wakeCount: 2,
      });
      expect(source.getSnapshot("replication").performance.buckets[0]?.ticks).toBe(0);
      expect(source.getSnapshot("replication").replication.latest).toMatchObject({
        localProgressWakeCount: 1,
        wakeCount: 2,
      });
      await waitForInvalidation();
      expect(replicationInvalidations).toBe(1);
    } finally {
      stop();
      source.dispose();
    }
  });
  test("coalesces concurrent forced refreshes into one trailing snapshot", async () => {
    const client = {} as EmbeddedClient;
    const first = deferred<ReturnType<typeof emptyRuntime>>();
    let calls = 0;
    const runtime = vi.fn(async () => {
      calls += 1;
      return calls === 1 ? first.promise : emptyRuntime();
    });
    createDevtoolsBridge(client, {
      canResetLocalStore: () => false,
      clearActivity: () => undefined,
      resetLocalStore: async () => undefined,
      runFunction: async () => undefined,
      runtime,
      snapshot: emptyClient,
    });
    const source = createEmbeddedDevtoolsSource(client);
    const refreshes = [source.refresh(), source.refresh(), source.refresh()];
    const callsBeforeRelease = runtime.mock.calls.length;
    first.resolve(emptyRuntime());
    await Promise.all(refreshes);
    source.dispose();

    expect(callsBeforeRelease).toBe(1);
    expect(runtime).toHaveBeenCalledTimes(2);
  });

  test("data events refresh only changed application table counts", async () => {
    vi.useFakeTimers();
    const client = {} as EmbeddedClient;
    const runtimeSnapshot = {
      ...emptyRuntime(),
      data: [{ name: "documents", rowCount: 0, system: false }],
    };
    const runtime = vi.fn(async (request: { kind: string }) =>
      request.kind === "tableCounts" ? { documents: 1 } : runtimeSnapshot,
    );
    const bridge = createDevtoolsBridge(client, {
      canResetLocalStore: () => false,
      clearActivity: () => undefined,
      resetLocalStore: async () => undefined,
      runFunction: async () => undefined,
      runtime,
      snapshot: emptyClient,
    });
    const source = createEmbeddedDevtoolsSource(client);
    let invalidations = 0;
    const stop = source.subscribe("data", () => {
      invalidations += 1;
    });
    try {
      await vi.runAllTimersAsync();
      runtime.mockClear();
      invalidations = 0;
      bridge.emit({
        at: 1,
        changedTables: ["documents"],
        deletes: [],
        docWrites: [],
        source: "remote",
        type: "data",
      });
      await vi.runAllTimersAsync();
      expect(runtime).toHaveBeenCalledOnce();
      expect(runtime).toHaveBeenCalledWith({ kind: "tableCounts", tables: ["documents"] });
      expect(source.getSnapshot("data").data).toEqual([
        { name: "documents", rowCount: 1, system: false },
      ]);
      expect(invalidations).toBe(1);

      runtime.mockClear();
      invalidations = 0;
      bridge.emit({
        at: 2,
        changedTables: ["_id_mappings"],
        deletes: [],
        docWrites: [],
        source: "remote",
        type: "data",
      });
      await vi.runAllTimersAsync();
      expect(runtime).not.toHaveBeenCalled();
      expect(invalidations).toBe(0);
    } finally {
      stop();
      source.dispose();
      vi.useRealTimers();
    }
  });

  test("bounds continuous data count refreshes to one in flight and one trailing read", async () => {
    vi.useFakeTimers();
    const client = {} as EmbeddedClient;
    const firstCounts = deferred<Record<string, number>>();
    let countReads = 0;
    const runtime = vi.fn(async (request: { kind: string }) => {
      if (request.kind !== "tableCounts") return emptyRuntime();
      countReads += 1;
      return countReads === 1 ? firstCounts.promise : { documents: 2 };
    });
    const bridge = createDevtoolsBridge(client, {
      canResetLocalStore: () => false,
      clearActivity: () => undefined,
      resetLocalStore: async () => undefined,
      runFunction: async () => undefined,
      runtime,
      snapshot: emptyClient,
    });
    const source = createEmbeddedDevtoolsSource(client);
    const stop = source.subscribe("data", () => undefined);
    try {
      await vi.runAllTimersAsync();
      runtime.mockClear();
      bridge.emit({
        at: 1,
        changedTables: ["documents"],
        deletes: [],
        docWrites: [],
        source: "remote",
        type: "data",
      });
      await vi.advanceTimersByTimeAsync(100);
      for (let at = 2; at < 22; at += 1) {
        bridge.emit({
          at,
          changedTables: ["documents"],
          deletes: [],
          docWrites: [],
          source: "remote",
          type: "data",
        });
      }
      await vi.advanceTimersByTimeAsync(1_000);
      expect(runtime).toHaveBeenCalledTimes(1);

      firstCounts.resolve({ documents: 1 });
      await vi.runAllTimersAsync();
      expect(runtime).toHaveBeenCalledTimes(2);
    } finally {
      firstCounts.resolve({ documents: 1 });
      stop();
      source.dispose();
      vi.useRealTimers();
    }
  });

  test("the first Activity subscription reads operations emitted before it subscribed", async () => {
    const client = {} as EmbeddedClient;
    const operation = {
      args: {},
      id: 1,
      kind: "query" as const,
      name: "documents:list",
      startedAt: 1,
      status: "success" as const,
    };
    let clientSnapshot = emptyClient();
    const snapshot = vi.fn(() => clientSnapshot);
    const bridge = createDevtoolsBridge(client, {
      canResetLocalStore: () => false,
      clearActivity: () => undefined,
      resetLocalStore: async () => undefined,
      runFunction: async () => undefined,
      runtime: async () => emptyRuntime(),
      snapshot,
    });
    const source = createEmbeddedDevtoolsSource(client);
    clientSnapshot = { ...clientSnapshot, operations: [operation] };
    bridge.emit({ ...operation, at: 1, phase: "finish", type: "operation" });
    expect(snapshot).toHaveBeenCalledTimes(1);

    const stopActivity = source.subscribe("activity", () => undefined);
    const stopReplication = source.subscribe("replication", () => undefined);
    try {
      expect(source.getSnapshot("activity").activity.operations).toEqual([operation]);
      expect(snapshot).toHaveBeenCalledTimes(2);

      bridge.emit({ at: 2, id: "runner:1", name: "watch.rerun", phase: "start", type: "span" });
      bridge.emit({ at: 3, attempt: 1, status: "idle", type: "remote" } as DiagnosticEvent);
      await waitForInvalidation();
      expect(snapshot).toHaveBeenCalledTimes(2);
    } finally {
      stopActivity();
      stopReplication();
      source.dispose();
    }
  });

  test("reuses unchanged client state across continuous remote diagnostics", async () => {
    const client = {} as EmbeddedClient;
    const snapshot = vi.fn(emptyClient);
    const bridge = createDevtoolsBridge(client, {
      canResetLocalStore: () => false,
      clearActivity: () => undefined,
      resetLocalStore: async () => undefined,
      runFunction: async () => undefined,
      runtime: async () => emptyRuntime(),
      snapshot,
    });
    const source = createEmbeddedDevtoolsSource(client);
    const stopReplication = source.subscribe("replication", () => undefined);
    const stopActivity = source.subscribe("activity", () => undefined);
    try {
      await source.refresh();
      expect(snapshot).toHaveBeenCalledTimes(1);
      for (let index = 0; index < 20; index++) {
        bridge.emit({
          at: index,
          attempt: index,
          status: "idle",
          type: "remote",
        } as DiagnosticEvent);
      }
      await waitForInvalidation();
      expect(snapshot).toHaveBeenCalledTimes(1);

      bridge.emit({
        at: 21,
        id: 1,
        kind: "query",
        name: "documents:list",
        phase: "finish",
        status: "success",
        type: "operation",
      });
      await waitForInvalidation();
      expect(snapshot).toHaveBeenCalledTimes(2);

      bridge.emit({
        at: 22,
        changedTables: ["documents"],
        deletes: [],
        docWrites: [],
        source: "remote",
        type: "data",
      });
      await waitForInvalidation();
      expect(snapshot).toHaveBeenCalledTimes(3);
    } finally {
      stopActivity();
      stopReplication();
      source.dispose();
    }
  });
});
