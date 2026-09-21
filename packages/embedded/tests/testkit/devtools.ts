import { vi } from "vitest";

import type { DevtoolsClient, DevtoolsRuntime } from "../../src/devtools/core/source";
import { Signal } from "../../src/lib/signal";
import type { EmbeddedConnectionState } from "../../src/runtime/client";
import type { RunnerDevtoolsSnapshot } from "../../src/runtime/runner";
import { Trace } from "../../src/runtime/trace";

export const IDLE_CONNECTION: EmbeddedConnectionState = {
  local: { status: "idle" },
  replication: { status: "disabled" },
};

export function emptyRuntime(): RunnerDevtoolsSnapshot {
  return {
    merge: [],
    data: [],
    functions: [],
    runtime: { role: "leader", tableCount: 0 },
    scheduler: { jobs: [] },
    schema: [],
    storage: { dirtyHeads: [], files: [], idMappings: [], projections: [], uploads: [] },
  };
}

/** A runtime bridge whose snapshot and counts reads are spied on. */
export function devtoolsRuntime(
  snapshot: () => Promise<RunnerDevtoolsSnapshot> = async () => emptyRuntime(),
  overrides: Partial<DevtoolsRuntime> = {},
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

/** A client whose trace and connection cell the test drives directly. */
export function devtoolsClient<R extends DevtoolsRuntime>(devtools: R) {
  return {
    trace: new Trace("test"),
    connection: new Signal(IDLE_CONNECTION),
    devtools,
  } satisfies DevtoolsClient;
}
