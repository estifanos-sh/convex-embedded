import { describe, expect, test, vi } from "vitest";

import { createEmbeddedDevtoolsSource } from "../../src/devtools/core/source";
import { runtimeFailureRecovery } from "../../src/devtools/core/runtime-failure";
import { createDevtoolsBridge } from "../../src/runtime/bridge";
import type { EmbeddedClient } from "../../src/runtime/client";
import type { DiagnosticEvent } from "../../src/runtime/events";

const emptyClient = () => ({
  closed: false,
  operations: [],
  queries: [],
  runnerId: "runner",
  uploads: [],
});

const emptyRuntime = () => ({
  crdt: [],
  data: [],
  functions: [],
  runtime: { role: "leader", tableCount: 0 },
  scheduler: { jobs: [] },
  schema: [],
  storage: { dirtyHeads: [], files: [], idMappings: [], projections: [], uploads: [] },
});

const waitForInvalidation = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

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
